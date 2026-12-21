//! Flow tests (`NAME_test.star`): each `test_*` function runs the flow under test against a
//! script of call results, through the same step function as a real run, and asserts on what
//! happened. Tests touch no daemon state: the scripted [`CallHandler`] is the only "daemon".
//!
//! The test file sees the flow globals plus `fake.*` (typed values with defaults), `expect`,
//! `expect_error`, `answer`, `run_flow`, `assert_eq` and `assert_true`
//! (`priv/notes/flows-contracts.md`, "Flow tests"). The check pipeline (`super::check`) turns a
//! failing test into a `test` stage diagnostic.

use std::cell::{Cell, RefCell};
use std::fmt;
use std::sync::Arc;

use allocative::Allocative;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json, json};
use starlark::any::ProvidesStaticType;
use starlark::environment::{Globals, GlobalsBuilder, LibraryExtension, Module};
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::starlark_simple_value;
use starlark::syntax::AstModule;
use starlark::syntax::ast::StmtP;
use starlark::typing::Ty;
use starlark::values::dict::DictRef;
use starlark::values::list::{AllocList, ListRef};
use starlark::values::none::{NoneOr, NoneType};
use starlark::values::{Heap, NoSerialize, StarlarkValue, Value, ValueLike, starlark_value};

use super::evaluate::{
    Limits, Operations, Sources, Step, evaluate_metered, larger_than, line_of, too_deep,
    too_deep_message, too_large_message,
};
use super::{MAX_TESTS, MAX_VALUE_BYTES};
use crate::flows::api::call::{Answer, Call, CallHandler};
use crate::flows::api::values::{Agent, Card, Event, Field, Task, Worktree};
use crate::flows::api::{dialect, modules};
use crate::flows::store::Outcome;

/// The outcome of one `test_*` function.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct TestResult {
    pub(crate) name: String,
    pub(crate) passed: bool,
    /// Why it failed; empty when it passed.
    pub(crate) message: String,
    /// 1-based line in the test file of the failure.
    pub(crate) line: Option<u32>,
    /// Every call the flow made across this test's `run_flow`s, in order.
    pub(crate) calls: Vec<TestCall>,
    /// `print` output of the test file (top level and the test), never the daemon's stderr.
    pub(crate) output: Vec<String>,
}

/// One call the flow under test made, and the scripted answer (`None` for the call it
/// suspended at when the script ran out).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct TestCall {
    pub(crate) call: Call,
    pub(crate) outcome: Option<Outcome>,
}

/// A test file that cannot run at all (syntax or top-level error): one diagnostic, no results.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct TestFileError {
    pub(crate) message: String,
    pub(crate) line: Option<u32>,
}

/// Runs every `test_*` function of `test_text` (in file order) against the flow `entry` in
/// `sources`. Each test gets a fresh module. One operation budget (and `limits.deadline`)
/// covers the whole file, every `run_flow` inside it included, so a file's total work is
/// bounded whatever its tests do; once it runs out, the remaining tests fail with the reason.
pub(crate) fn run_tests(
    sources: &Sources,
    entry: &str,
    test_path: &str,
    test_text: &str,
    limits: Limits,
) -> Result<Vec<TestResult>, TestFileError> {
    let ast = parse(test_path, test_text)?;
    let names = test_names(&ast);
    if names.len() > MAX_TESTS {
        return Err(TestFileError {
            message: format!(
                "the test file has {} tests; a file may have at most {MAX_TESTS}",
                names.len()
            ),
            line: None,
        });
    }
    let globals = test_globals();
    let ops = Arc::new(Operations::new(&limits));
    let mut results = Vec::with_capacity(names.len());
    for name in names {
        if ops.exceeded() {
            results.push(TestResult::stopped(&name, ops.stop_message()));
            continue;
        }
        // Each test evaluates the file again, so module state never leaks between tests.
        let ast = parse(test_path, test_text)?;
        let file = TestFile {
            sources,
            entry,
            test_path,
            globals: &globals,
            journal: limits.journal,
            ops: &ops,
        };
        results.push(run_one(&file, ast, &name)?);
    }
    Ok(results)
}

/// What every test of one file shares.
struct TestFile<'a> {
    sources: &'a Sources,
    entry: &'a str,
    test_path: &'a str,
    globals: &'a Globals,
    journal: usize,
    ops: &'a Arc<Operations>,
}

impl TestResult {
    /// A test the file's budget or deadline stopped before it ran.
    fn stopped(name: &str, message: String) -> Self {
        Self {
            name: name.to_owned(),
            passed: false,
            message,
            line: None,
            calls: Vec::new(),
            output: Vec::new(),
        }
    }
}

fn parse(test_path: &str, test_text: &str) -> Result<AstModule, TestFileError> {
    AstModule::parse(test_path, test_text.to_owned(), &dialect()).map_err(|error| TestFileError {
        message: error.without_diagnostic().to_string(),
        line: error
            .span()
            .map(|span| line_of(span.resolve_span().begin.line)),
    })
}

/// Top-level `def test_*` names in file order.
fn test_names(ast: &AstModule) -> Vec<String> {
    let statement = ast.statement();
    let statements = match &statement.node {
        StmtP::Statements(statements) => statements.iter().collect(),
        _ => vec![statement],
    };
    statements
        .into_iter()
        .filter_map(|statement| match &statement.node {
            StmtP::Def(def) if def.name.ident.starts_with("test_") => Some(def.name.ident.clone()),
            _ => None,
        })
        .collect()
}

fn run_one(file: &TestFile, ast: AstModule, name: &str) -> Result<TestResult, TestFileError> {
    let (test_path, ops) = (file.test_path, file.ops);
    let ctx = TestContext {
        sources: file.sources,
        entry: file.entry,
        journal: file.journal,
        ops,
        calls: RefCell::new(Vec::new()),
        divergence: RefCell::new(None),
        output: RefCell::new(Vec::new()),
    };
    let printer = Captured(&ctx.output);
    let outcome = Module::with_temp_heap(|module| {
        let mut eval = Evaluator::new(&module);
        eval.extra = Some(&ctx);
        // Before the module runs: top-level prints are captured too.
        eval.set_print_handler(&printer);
        let meter = ops
            .instrument(&mut eval, &module)
            .map_err(|error| TestFileError {
                message: error.to_string(),
                line: None,
            })?;
        let evaluated = eval.eval_module(ast, file.globals);
        meter.settle(&eval);
        if let Err(error) = evaluated {
            let line = error_line(&error, test_path);
            // The file's budget ran out in this test's copy of the top level: the test fails,
            // the file is fine.
            if ops.exceeded() {
                return Ok(Err((ops.stop_message(), line)));
            }
            return Err(TestFileError {
                message: error.without_diagnostic().to_string(),
                line,
            });
        }
        let Some(function) = module.get(name) else {
            return Ok(Err((format!("{name} is not defined"), None)));
        };
        let returned = eval.eval_function(function, &[], &[]);
        meter.settle(&eval);
        Ok(returned
            .map(|_| ())
            .map_err(|error| (stopped_message(ops, &error), error_line(&error, test_path))))
    })?;
    // A divergence fails the test whatever the test did with the result, and its message wins
    // over a later assertion that only saw the status.
    let (passed, message, line) = match (ctx.divergence.take(), outcome) {
        (None, Ok(())) => (true, String::new(), None),
        (Some((message, line)), _) | (None, Err((message, line))) => (false, message, line),
    };
    Ok(TestResult {
        name: name.to_owned(),
        passed,
        message,
        line,
        calls: ctx.calls.take(),
        output: ctx.output.take(),
    })
}

/// The message of a test that stopped: the operation limit when the budget ran out (starlark's
/// own tick-limit error says nothing useful), else the error.
fn stopped_message(ops: &Operations, error: &starlark::Error) -> String {
    if ops.exceeded() {
        return ops.stop_message();
    }
    error.without_diagnostic().to_string()
}

/// The innermost line in the test file the error passed through.
fn error_line(error: &starlark::Error, test_path: &str) -> Option<u32> {
    if let Some(span) = error.span().filter(|span| span.filename() == test_path) {
        return Some(line_of(span.resolve_span().begin.line));
    }
    error
        .call_stack()
        .frames
        .iter()
        .rev()
        .filter_map(|frame| frame.location.as_ref())
        .find(|span| span.filename() == test_path)
        .map(|span| line_of(span.resolve_span().begin.line))
}

/// The per-test context in the test evaluator's `extra`.
#[derive(ProvidesStaticType)]
struct TestContext<'a> {
    /// The first `run_flow` that diverged from its script: message and test-file line.
    divergence: RefCell<Option<(String, Option<u32>)>>,
    output: RefCell<Vec<String>>,
    sources: &'a Sources,
    entry: &'a str,
    journal: usize,
    /// The test file's budget, shared with every `run_flow`.
    ops: &'a Arc<Operations>,
    calls: RefCell<Vec<TestCall>>,
}

fn test_context<'e>(eval: &'e Evaluator) -> starlark::Result<&'e TestContext<'e>> {
    eval.extra
        .and_then(|extra| extra.downcast_ref::<TestContext>())
        .ok_or_else(|| other("run_flow() works only in flow tests"))
}

fn other(message: impl Into<String>) -> starlark::Error {
    starlark::Error::new_other(anyhow::anyhow!("{}", message.into()))
}

/// Collects a test file's `print` output.
struct Captured<'c>(&'c RefCell<Vec<String>>);

impl starlark::PrintHandler for Captured<'_> {
    fn println(&self, text: &str) -> starlark::Result<()> {
        self.0.borrow_mut().push(text.to_owned());
        Ok(())
    }
}

// ── Globals ────────────────────────────────────────────────────────────

/// The flow globals (as `api::globals()` composes them) plus the test API.
pub(crate) fn test_globals() -> Globals {
    GlobalsBuilder::extended_by(&[
        LibraryExtension::StructType,
        LibraryExtension::Json,
        LibraryExtension::Typing,
        LibraryExtension::Print,
    ])
    .with(modules::core)
    .with_namespace("param", modules::param_module)
    .with_namespace("card", modules::card_module)
    .with_namespace("task", modules::task_module)
    .with_namespace("worker", modules::worker_module)
    .with_namespace("flows", modules::flow_module)
    .with_namespace("agent", modules::agent_module)
    .with_namespace("worktree", modules::worktree_module)
    .with_namespace("checks", modules::checks_module)
    .with_namespace("ask", modules::ask_module)
    .with_namespace("notify", modules::notify_module)
    .with_namespace("host", modules::host_module)
    .with(test_module)
    .with_namespace("fake", fake_module)
    .build()
}

#[starlark_module]
#[starlark_types(Expect as Expect, FlowRun as FlowRun)]
fn test_module(builder: &mut GlobalsBuilder) {
    /// The next call's name and its result: fields as keywords (`expect("worktree.rebase",
    /// ok=True)`) or a whole value as the second argument (`expect("agent.attached", [a])`).
    fn expect<'v>(
        #[starlark(require = pos)] name: &str,
        #[starlark(require = pos, default = NoneOr::None)] result: NoneOr<Value<'v>>,
        #[starlark(kwargs)] fields: DictRef<'v>,
    ) -> starlark::Result<Expect> {
        let value = match result.into_option() {
            Some(_) if !fields.is_empty() => {
                return Err(other(format!(
                    "expect(\"{name}\"): give a whole result or fields, not both"
                )));
            }
            Some(result) => result.to_json_value().map_err(starlark::Error::new_other)?,
            None => fields_json(&fields)?,
        };
        if too_deep(&value) {
            return Err(other(format!(
                "expect(\"{name}\"): the result is a {}",
                too_deep_message()
            )));
        }
        if larger_than(&value, MAX_VALUE_BYTES) {
            return Err(other(format!(
                "expect(\"{name}\"): {}",
                too_large_message("the result")
            )));
        }
        Ok(Expect {
            name: name.to_owned(),
            outcome: Outcome::Value(value),
            items: None,
        })
    }

    /// The next call's name; it raises `message` in the flow.
    fn expect_error(
        #[starlark(require = pos)] name: &str,
        #[starlark(require = pos)] message: &str,
    ) -> starlark::Result<Expect> {
        Ok(Expect {
            name: name.to_owned(),
            outcome: Outcome::Error(message.to_owned()),
            items: None,
        })
    }

    /// The user's answer to the next `ask.host`. `items` maps item keys to `True` (ticked),
    /// `False` (cleared), `"text"` (ticked with that text) or `[ticked, "text"]`; the ask's
    /// other items keep their defaults.
    fn answer<'v>(
        #[starlark(require = pos)] choice: &str,
        #[starlark(default = "")] comment: &str,
        #[starlark(require = named, default = NoneOr::None)] items: NoneOr<DictRef<'v>>,
    ) -> starlark::Result<Expect> {
        let picks = match items.into_option() {
            Some(items) => items
                .iter()
                .map(|(key, value)| ItemPick::parse(key, value))
                .collect::<starlark::Result<Vec<_>>>()?,
            None => Vec::new(),
        };
        Ok(Expect {
            name: "ask.host".to_owned(),
            outcome: Outcome::Value(json!({
                "$type": "Answer", "decision": "d1", "choice": choice, "comment": comment,
                "by": "host", "expired": false, "items": [],
            })),
            items: Some(picks),
        })
    }

    /// Runs the flow under test with `inputs` against `script`; returns what happened.
    fn run_flow<'v>(
        #[starlark(require = named, default = NoneOr::None)] inputs: NoneOr<DictRef<'v>>,
        #[starlark(require = named, default = NoneOr::None)] script: NoneOr<Value<'v>>,
        #[starlark(require = named, default = NoneOr::None)] event: NoneOr<Value<'v>>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<FlowRun> {
        let inputs = match inputs.into_option() {
            Some(inputs) => fields_json(&inputs)?,
            None => json!({}),
        };
        let script = script_of(script.into_option())?;
        let event = event
            .into_option()
            .map(|event| event.to_json_value().map_err(starlark::Error::new_other))
            .transpose()?;
        let ctx = test_context(eval)?;
        let handler = Scripted::new(script);
        let evaluation = evaluate_metered(
            ctx.sources,
            ctx.entry,
            &inputs,
            event.as_ref(),
            &handler,
            ctx.journal,
            ctx.ops,
        );
        let calls = handler.calls.take();
        let run = FlowRun::from_evaluation(
            &evaluation.step,
            evaluation.diverged,
            &calls,
            evaluation.log,
            evaluation.line,
        );
        if evaluation.diverged && ctx.divergence.borrow().is_none() {
            let flow_line = evaluation
                .line
                .map_or_else(String::new, |line| format!(" at {}:{line}", ctx.entry));
            // The divergence error names the expected and the actual call.
            let message = format!(
                "run_flow diverged from its script{flow_line}: {}",
                run.error
            );
            let line = eval
                .call_stack_top_location()
                .map(|span| line_of(span.resolve_span().begin.line));
            *ctx.divergence.borrow_mut() = Some((message, line));
        }
        ctx.calls.borrow_mut().extend(calls);
        Ok(run)
    }

    fn assert_eq<'v>(
        a: Value<'v>,
        b: Value<'v>,
        #[starlark(require = named, default = "")] msg: &str,
    ) -> starlark::Result<NoneType> {
        if a.equals(b)? {
            return Ok(NoneType);
        }
        let detail = if msg.is_empty() {
            String::new()
        } else {
            format!(": {msg}")
        };
        Err(other(format!(
            "assert_eq failed: {} != {}{detail}",
            a.to_repr(),
            b.to_repr()
        )))
    }

    fn assert_true<'v>(
        x: Value<'v>,
        #[starlark(default = "")] msg: &str,
    ) -> starlark::Result<NoneType> {
        if x.to_bool() {
            return Ok(NoneType);
        }
        let detail = if msg.is_empty() {
            String::new()
        } else {
            format!(": {msg}")
        };
        Err(other(format!(
            "assert_true failed: {}{detail}",
            x.to_repr()
        )))
    }
}

/// Keyword arguments as a JSON object; typed values keep all their fields (not references).
fn fields_json(fields: &DictRef) -> starlark::Result<Json> {
    let mut map = Map::new();
    for (key, value) in fields.iter() {
        let key = key
            .unpack_str()
            .ok_or_else(|| other("keyword names must be strings"))?;
        map.insert(
            key.to_owned(),
            value.to_json_value().map_err(starlark::Error::new_other)?,
        );
    }
    Ok(Json::Object(map))
}

fn script_of(script: Option<Value>) -> starlark::Result<Vec<Expect>> {
    let Some(script) = script else {
        return Ok(Vec::new());
    };
    let list = ListRef::from_value(script)
        .ok_or_else(|| other("run_flow(script=) takes a list of expect(...) entries"))?;
    list.iter()
        .map(|item| {
            item.downcast_ref::<Expect>().cloned().ok_or_else(|| {
                other(format!(
                    "run_flow(script=): {} is not an expect(...) entry",
                    item.to_repr()
                ))
            })
        })
        .collect()
}

// ── fake.* ─────────────────────────────────────────────────────────────

#[starlark_module]
fn fake_module(builder: &mut GlobalsBuilder) {
    /// A worktree; `id` and `branch` default to `name`.
    fn worktree<'v>(#[starlark(kwargs)] fields: DictRef<'v>) -> starlark::Result<Worktree> {
        let fields = fields_json(&fields)?;
        let name = text(&fields, "name", "w");
        fake(
            "worktree",
            json!({"id": name, "name": name, "project": "p", "branch": name, "base": "main",
                   "head": "0000000", "cards": []}),
            fields,
        )
    }

    /// A card; `id` and `title` default to `key`.
    fn card<'v>(#[starlark(kwargs)] fields: DictRef<'v>) -> starlark::Result<Card> {
        let fields = fields_json(&fields)?;
        let key = text(&fields, "key", "SW-1");
        fake(
            "card",
            json!({"id": key, "key": key, "title": key, "column": "in_progress",
                   "column_name": "In progress", "labels": [], "project": "p"}),
            fields,
        )
    }

    /// An agent; `id` defaults to `name`.
    fn agent<'v>(#[starlark(kwargs)] fields: DictRef<'v>) -> starlark::Result<Agent> {
        let fields = fields_json(&fields)?;
        let name = text(&fields, "name", "agent");
        fake("agent", json!({"id": name, "name": name}), fields)
    }

    /// A finished, successful task.
    fn task<'v>(#[starlark(kwargs)] fields: DictRef<'v>) -> starlark::Result<Task> {
        fake(
            "task",
            json!({"id": "t1", "status": "done", "sender": "host", "recipient": "agent",
                   "fields": {}, "ok": true}),
            fields_json(&fields)?,
        )
    }

    /// A workspace event (a trigger or a `wait_event` result).
    fn event<'v>(#[starlark(kwargs)] fields: DictRef<'v>) -> starlark::Result<Event> {
        fake(
            "event",
            json!({"seq": 1, "source": "board", "kind": "card.moved", "project": "p",
                   "actor": "host", "details": {}}),
            fields_json(&fields)?,
        )
    }
}

fn text(fields: &Json, key: &str, default: &str) -> String {
    fields
        .get(key)
        .and_then(Json::as_str)
        .unwrap_or(default)
        .to_owned()
}

/// Builds a typed value from defaults and given fields; an unknown field is an error.
fn fake<T: DeserializeOwned + Serialize + Default>(
    kind: &str,
    defaults: Json,
    fields: Json,
) -> starlark::Result<T> {
    let known = serde_json::to_value(T::default()).map_err(starlark::Error::new_other)?;
    let mut value = match defaults {
        Json::Object(map) => map,
        _ => Map::new(),
    };
    if let Json::Object(fields) = fields {
        for (key, field) in fields {
            if known.get(&key).is_none() || key == "$type" {
                return Err(other(format!("fake.{kind}() has no field `{key}`")));
            }
            value.insert(key, field);
        }
    }
    serde_json::from_value(Json::Object(value))
        .map_err(|error| other(format!("fake.{kind}(): {error}")))
}

// ── Script ─────────────────────────────────────────────────────────────

/// One scripted call result, built by `expect`, `expect_error` or `answer`.
#[derive(Clone, Debug, ProvidesStaticType, Allocative, NoSerialize)]
pub(crate) struct Expect {
    name: String,
    #[allocative(skip)]
    outcome: Outcome,
    /// `answer`'s item picks, applied to the items the ask turns out to have.
    #[allocative(skip)]
    items: Option<Vec<ItemPick>>,
}

/// One `answer(items=)` entry: what it sets on the row named `key`.
#[derive(Clone, Debug)]
struct ItemPick {
    key: String,
    checked: bool,
    text: String,
}

impl ItemPick {
    fn parse(key: Value, value: Value) -> starlark::Result<Self> {
        let key = key
            .unpack_str()
            .ok_or_else(|| other("answer(items=): item keys must be strings"))?
            .to_owned();
        let pair = ListRef::from_value(value).and_then(|list| match list.content() {
            [checked, text] => Some((checked.unpack_bool()?, text.unpack_str()?)),
            _ => None,
        });
        let (checked, text) = match (value.unpack_bool(), value.unpack_str(), pair) {
            (Some(checked), _, _) => (checked, ""),
            (_, Some(text), _) => (true, text),
            (_, _, Some(pair)) => pair,
            _ => {
                return Err(other(format!(
                    "answer(items=): `{key}` must be True, False, \"text\" or [bool, \"text\"]"
                )));
            }
        };
        Ok(Self {
            key,
            checked,
            text: text.to_owned(),
        })
    }
}

/// The answer's `items`: each of the ask's items in order, picked or at its default. A pick
/// the Inbox would refuse (an unknown key, a ticked required row without text) is an error.
fn answered_items(picks: &[ItemPick], call: &Call) -> Result<Json, String> {
    let asked = call
        .args
        .get("items")
        .and_then(Json::as_array)
        .cloned()
        .unwrap_or_default();
    if let Some(unknown) = picks
        .iter()
        .find(|pick| !asked.iter().any(|item| item["key"] == pick.key.as_str()))
    {
        return Err(format!(
            "answer(items=) names `{}`, which the ask has no item for",
            unknown.key
        ));
    }
    let mut answered = Vec::with_capacity(asked.len());
    for item in &asked {
        let key = item["key"].as_str().unwrap_or_default();
        let (checked, text) = match picks.iter().find(|pick| pick.key == key) {
            Some(pick) => (pick.checked, pick.text.as_str()),
            None => (item["checked"].as_bool().unwrap_or(true), ""),
        };
        if checked && text.is_empty() && item["input"] == "required" {
            return Err(format!(
                "answer(items=): the ticked item `{key}` needs text"
            ));
        }
        if !text.is_empty() && item["input"] == "none" {
            return Err(format!("answer(items=): the item `{key}` takes no text"));
        }
        answered.push(json!({"$type": "ItemAnswer", "key": key, "checked": checked, "text": text}));
    }
    Ok(Json::Array(answered))
}

impl fmt::Display for Expect {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "<expect {}>", self.name)
    }
}

starlark_simple_value!(Expect);

#[starlark_value(type = "Expect")]
impl<'v> StarlarkValue<'v> for Expect {
    fn attr_ty(_attribute: &str) -> Option<Ty> {
        None
    }
}

/// Answers calls from the script in order. A call whose name differs from the script's next
/// entry diverges; past the script's end the flow waits (suspends).
struct Scripted {
    script: Vec<Expect>,
    position: Cell<usize>,
    calls: RefCell<Vec<TestCall>>,
}

impl Scripted {
    fn new(script: Vec<Expect>) -> Self {
        Self {
            script,
            position: Cell::new(0),
            calls: RefCell::new(Vec::new()),
        }
    }
}

impl CallHandler for Scripted {
    fn answer(&self, call: &Call) -> Answer {
        let position = self.position.get();
        let Some(expected) = self.script.get(position) else {
            self.calls.borrow_mut().push(TestCall {
                call: call.clone(),
                outcome: None,
            });
            return Answer::Pending;
        };
        if expected.name != call.name {
            self.calls.borrow_mut().push(TestCall {
                call: call.clone(),
                outcome: None,
            });
            return Answer::Diverged(format!(
                "the script expects {} as call {position}, the flow called {}",
                expected.name, call.name
            ));
        }
        self.position.set(position.saturating_add(1));
        let mut outcome = expected.outcome.clone();
        if let (Some(picks), Outcome::Value(answer)) = (&expected.items, &mut outcome) {
            match answered_items(picks, call) {
                Ok(items) => answer["items"] = items,
                Err(message) => {
                    self.calls.borrow_mut().push(TestCall {
                        call: call.clone(),
                        outcome: None,
                    });
                    return Answer::Diverged(message);
                }
            }
        }
        self.calls.borrow_mut().push(TestCall {
            call: call.clone(),
            outcome: Some(outcome.clone()),
        });
        match &outcome {
            Outcome::Value(value) => Answer::Value(value.clone()),
            Outcome::Error(message) => Answer::Error(message.clone()),
        }
    }
}

// ── run_flow() result ──────────────────────────────────────────────────

/// What `run_flow` returns: strict attributes, so a typo in a test fails its check.
#[derive(Clone, Debug, Default, ProvidesStaticType, Allocative, NoSerialize)]
pub(crate) struct FlowRun {
    /// `done`, `failed`, `waiting` (the script ran out) or `diverged`.
    #[allocative(skip)]
    status: String,
    /// `main`'s return value when done.
    #[allocative(skip)]
    value: Json,
    /// The failure or divergence message; empty otherwise.
    #[allocative(skip)]
    error: String,
    /// Names of the calls the flow made, the one it waits at included.
    #[allocative(skip)]
    calls: Vec<String>,
    /// Arguments of those calls, typed values as references (`{"$ref": "worktree", ...}`).
    #[allocative(skip)]
    args: Vec<Json>,
    #[allocative(skip)]
    log: Vec<String>,
    /// Line in the flow where it stopped (waiting, failed or diverged); 0 when done.
    #[allocative(skip)]
    line: i64,
}

impl FlowRun {
    fn from_evaluation(
        step: &Step,
        diverged: bool,
        calls: &[TestCall],
        log: Vec<String>,
        line: Option<u32>,
    ) -> Self {
        let (status, value, error) = match step {
            Step::Next(_) => ("waiting", Json::Null, String::new()),
            Step::Done(value) => ("done", value.clone(), String::new()),
            Step::Failed { message, .. } if diverged => ("diverged", Json::Null, message.clone()),
            Step::Failed { message, .. } => ("failed", Json::Null, message.clone()),
        };
        Self {
            status: status.to_owned(),
            value,
            error,
            calls: calls.iter().map(|c| c.call.name.clone()).collect(),
            args: calls.iter().map(|c| c.call.args.clone()).collect(),
            log,
            line: line.map_or(0, i64::from),
        }
    }
}

impl fmt::Display for FlowRun {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "<FlowRun {}>", self.status)
    }
}

starlark_simple_value!(FlowRun);

#[starlark_value(type = "FlowRun")]
impl<'v> StarlarkValue<'v> for FlowRun {
    fn get_attr(&self, attribute: &str, heap: Heap<'v>) -> Option<Value<'v>> {
        Some(match attribute {
            "status" => self.status.alloc(heap),
            // A typed record keeps its type (`r.value.ok`); plain data stays dicts and lists.
            "value" if self.value.get("$type").is_some() => self.value.alloc(heap),
            "value" => heap.alloc(self.value.clone()),
            "error" => self.error.alloc(heap),
            "calls" => self.calls.alloc(heap),
            // Dicts, not structs: tests index arguments by name (`r.args[0]["onto"]`).
            "args" => heap.alloc(AllocList(
                self.args.iter().map(|args| heap.alloc(args.clone())),
            )),
            "log" => self.log.alloc(heap),
            "line" => self.line.alloc(heap),
            _ => return None,
        })
    }

    fn has_attr(&self, attribute: &str, _heap: Heap<'v>) -> bool {
        Self::attr_ty(attribute).is_some()
    }

    fn dir_attr(&self) -> Vec<String> {
        FLOW_RUN_ATTRS
            .iter()
            .map(|name| (*name).to_owned())
            .collect()
    }

    fn attr_ty(attribute: &str) -> Option<Ty> {
        Some(match attribute {
            "status" | "error" => String::ty(),
            "value" => Json::ty(),
            "calls" | "log" => <Vec<String>>::ty(),
            "args" => Ty::list(Ty::dict(Ty::string(), Ty::any())),
            "line" => i64::ty(),
            _ => return None,
        })
    }
}

const FLOW_RUN_ATTRS: [&str; 7] = ["status", "value", "error", "calls", "args", "log", "line"];

#[cfg(test)]
#[path = "testing_tests.rs"]
mod tests;
