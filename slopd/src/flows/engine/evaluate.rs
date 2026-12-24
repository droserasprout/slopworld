//! The step function: one pure evaluation of a flow (SW-690, "Replay" in the plan).
//!
//! [`evaluate`] parses the entry file, runs its top level with a [`FlowContext`], requires
//! exactly one `flow(...)` declaration and calls the declared `main` with the run's inputs. Every
//! API call goes to the given [`CallHandler`]: the engine's replay (`super::replay`) or a flow
//! test's script (`super::testing`). The first call the handler cannot answer stops evaluation
//! with [`Step::Next`]; nothing survives between evaluations except what the caller stores.
//!
//! This module also owns the two per-evaluation guards: the operation limit (statements counted
//! through the evaluator's statement hook) and the journal cap (calls per run). `load()` resolves
//! through the given sources only, so a run sees exactly the files it pinned.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Instant;

use allocative::Allocative;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use sha2::{Digest, Sha256};
use starlark::PrintHandler;
use starlark::any::ProvidesStaticType;
use starlark::codemap::FileSpanRef;
use starlark::environment::{FrozenModule, Globals, Module};
use starlark::eval::{Arguments, BeforeStmtFunc, BeforeStmtFuncDyn, Evaluator, FileLoader};
use starlark::starlark_simple_value;
use starlark::syntax::AstModule;
use starlark::values::{
    FrozenHeapName, FrozenValue, NoSerialize, StarlarkValue, Value, starlark_value,
};

use super::{MAX_JOURNAL, MAX_OPERATIONS, MAX_VALUE_BYTES, MAX_VALUE_DEPTH};
use crate::flows::api::call::{Answer, Call, CallHandler, FlowContext, Interrupt};
use crate::flows::api::decl::{FlowDecl, MAIN};
use crate::flows::api::values::from_json;
use crate::flows::api::{dialect, globals};

/// Flow files by path relative to the project's flow directory (`deliver.star`, `lib.star`).
/// The engine fills it from the run's pinned hashes; the check pipeline from the editor.
pub(crate) type Sources = BTreeMap<String, String>;

/// What one evaluation decided.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "step", content = "value", rename_all = "snake_case")]
pub(crate) enum Step {
    /// The first call the handler could not answer; the engine executes it next.
    Next(Call),
    /// `main` returned this value.
    Done(Json),
    /// The run fails: a script error, a divergence from the journal, or a limit. `line` is
    /// 1-based in the entry file when the failure has a position there.
    Failed { message: String, line: Option<u32> },
}

/// Bounds of one evaluation.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    /// Statements executed, across the entry file and every loaded file.
    pub(crate) operations: u64,
    /// Calls answered or suspended at; the call after the last allowed one fails the run.
    pub(crate) journal: usize,
    /// Wall-clock end of the work (the check route's tests); none for runs, whose evaluations
    /// the operation budget bounds.
    pub(crate) deadline: Option<Instant>,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            operations: MAX_OPERATIONS,
            journal: MAX_JOURNAL,
            deadline: None,
        }
    }
}

/// Everything one evaluation produced, for the engine and the flow-test runner.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Evaluation {
    pub(crate) step: Step,
    /// The failure is a divergence (the handler refused a call), not a script error.
    pub(crate) diverged: bool,
    /// `print` output in order. The engine keeps it only from evaluations that reached a new
    /// call (`Step::Next`) or ended; replayed prefixes print again on every evaluation.
    pub(crate) log: Vec<String>,
    /// The module's `flow(...)` declaration, when its top level got that far.
    pub(crate) declaration: Option<FlowDecl>,
    /// Every file `load()` resolved, path to sha256: what a run pins (`runs.loads`).
    pub(crate) loads: BTreeMap<String, String>,
    /// API calls the handler saw, the suspending one included.
    pub(crate) calls: usize,
    /// Operations spent (statements and `range()` items).
    pub(crate) operations: u64,
    /// 1-based line in the entry file where evaluation stopped early: the suspending call of a
    /// `Step::Next`, or the failure's line.
    pub(crate) line: Option<u32>,
    /// Where the suspending call of a `Step::Next` itself is, in a loaded file too: the
    /// journal's place.
    pub(crate) place: Option<Place>,
}

/// A line of a flow's source: of its own file, or of one it loads.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Place {
    /// The loaded file (`survey.star`); empty for the flow's own.
    pub(crate) path: String,
    /// 1-based.
    pub(crate) line: u32,
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.path.is_empty() {
            write!(f, "line {}", self.line)
        } else {
            write!(f, "{} line {}", self.path, self.line)
        }
    }
}

/// The step function of the contract: `evaluate(sources, entry, inputs, trigger_event, handler)`.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "runs step in children (`isolate::evaluate_isolated`)"
    )
)]
pub(crate) fn evaluate(
    sources: &Sources,
    entry: &str,
    inputs: &Json,
    trigger_event: Option<&Json>,
    handler: &dyn CallHandler,
) -> Step {
    evaluate_with(
        sources,
        entry,
        inputs,
        trigger_event,
        handler,
        Limits::default(),
    )
    .step
}

/// [`evaluate`] with explicit limits, returning the log, declaration and loads as well.
pub(crate) fn evaluate_with(
    sources: &Sources,
    entry: &str,
    inputs: &Json,
    trigger_event: Option<&Json>,
    handler: &dyn CallHandler,
    limits: Limits,
) -> Evaluation {
    let counter = Arc::new(Operations::new(&limits));
    evaluate_metered(
        sources,
        entry,
        inputs,
        trigger_event,
        handler,
        limits.journal,
        &counter,
    )
}

/// [`evaluate_with`] spending from a budget the caller shares (a test file's `run_flow`s).
pub(crate) fn evaluate_metered(
    sources: &Sources,
    entry: &str,
    inputs: &Json,
    trigger_event: Option<&Json>,
    handler: &dyn CallHandler,
    journal: usize,
    counter: &Arc<Operations>,
) -> Evaluation {
    let capped = Capped {
        inner: handler,
        calls: Cell::new(0),
        cap: journal,
    };
    let ctx = FlowContext::new(&capped);
    let loader = Loader::new(sources, flow_globals(), counter, &ctx.log);
    let spent_before = counter.count();
    let Stopped { step, line, place } = run(
        sources,
        entry,
        inputs,
        trigger_event,
        &ctx,
        &loader,
        counter,
    );
    let diverged = matches!(*ctx.interrupt.borrow(), Some(Interrupt::Diverged(_)));
    Evaluation {
        step,
        diverged,
        log: ctx.log.take(),
        declaration: ctx.declaration.take(),
        loads: loader.loads.take(),
        calls: capped.calls.get(),
        operations: counter.count().saturating_sub(spent_before),
        line,
        place,
    }
}

const NO_DECLARATION: &str =
    "the flow does not declare itself: call flow(name=..., on=..., main=...) once at the top level";

/// What the module's top level declares, for the check pipeline: no `main` runs.
#[derive(Clone, Debug, Default)]
pub(crate) struct Declared {
    pub(crate) declaration: Option<FlowDecl>,
    /// The top level failed (or never called `flow()`): message and 1-based line.
    pub(crate) failure: Option<(String, Option<u32>)>,
    /// An API call the top level made, which a flow must make from its functions.
    pub(crate) top_level_call: Option<(Call, Option<u32>)>,
    /// Whether `main` can be called with the declared inputs by name, chosen as evaluation
    /// chooses them ([`main_arguments`]); `None` when there is no `main` to ask.
    pub(crate) main_accepts_inputs: Option<bool>,
    /// The type of `flow(main=...)` when it is not a function (every start would fail).
    pub(crate) main_not_function: Option<String>,
}

/// Runs only the entry's top level (loads included) and reports its declaration.
pub(crate) fn declare(sources: &Sources, entry: &str, limits: Limits) -> Declared {
    let refuse = Suspending;
    let ctx = FlowContext::new(&refuse);
    let counter = Arc::new(Operations::new(&limits));
    let loader = Loader::new(sources, flow_globals(), &counter, &ctx.log);
    let ast = match parse(sources, entry) {
        Ok(ast) => ast,
        Err(step) => {
            return Declared {
                failure: failure_of(step),
                ..Declared::default()
            };
        }
    };
    let printer = LogPrinter { log: &ctx.log };
    Module::with_temp_heap(|module| {
        let mut eval = Evaluator::new(&module);
        eval.extra = Some(&ctx);
        eval.set_print_handler(&printer);
        eval.set_loader(&loader);
        let mut declared = Declared::default();
        let meter = match counter.instrument(&mut eval, &module) {
            Ok(meter) => meter,
            Err(error) => {
                declared.failure = Some((error.to_string(), None));
                return declared;
            }
        };
        let evaluated = eval.eval_module(ast, loader.globals);
        meter.settle(&eval);
        if let Err(error) = evaluated {
            let line = error_line(&error, entry);
            if let Some(Interrupt::Suspended(call)) = ctx.interrupt.borrow().clone() {
                declared.top_level_call = Some((call, line));
            } else {
                declared.failure = failure_of(stopped_step(&ctx, &counter, entry, &error, line));
            }
        }
        declared.declaration.clone_from(&ctx.declaration.borrow());
        if let Some(main) = module.get(MAIN)
            && main.parameters_spec().is_none()
            && main.get_type() != "function"
        {
            declared.main_not_function = Some(main.get_type().to_owned());
        }
        if let (Some(decl), Some(main)) = (&declared.declaration, module.get(MAIN))
            && let Some(spec) = main.parameters_spec()
        {
            let inputs: Vec<&str> = decl.inputs.iter().map(|(name, _)| name.as_str()).collect();
            let names = main_arguments(main, inputs);
            declared.main_accepts_inputs = Some(spec.can_fill_with_args(0, &names));
        }
        if declared.declaration.is_none()
            && declared.failure.is_none()
            && declared.top_level_call.is_none()
        {
            declared.failure = Some((NO_DECLARATION.to_owned(), None));
        }
        declared
    })
}

fn failure_of(step: Step) -> Option<(String, Option<u32>)> {
    match step {
        Step::Failed { message, line } => Some((message, line)),
        Step::Next(_) | Step::Done(_) => None,
    }
}

/// The handler of a declaration-only evaluation: every call suspends.
struct Suspending;

impl CallHandler for Suspending {
    fn answer(&self, _call: &Call) -> Answer {
        Answer::Pending
    }
}

/// The flow globals, built once per daemon rather than once per evaluation.
pub(crate) fn flow_globals() -> &'static Globals {
    static GLOBALS: LazyLock<Globals> = LazyLock::new(globals);
    &GLOBALS
}

/// Parses `path` from `sources` with the flows dialect.
pub(crate) fn parse(sources: &Sources, path: &str) -> Result<AstModule, Step> {
    let Some(text) = sources.get(path) else {
        return Err(failed(format!("flow file `{path}` is missing"), None));
    };
    AstModule::parse(path, text.clone(), &dialect()).map_err(|error| {
        let line = error
            .span()
            .filter(|span| span.filename() == path)
            .map(|span| line_of(span.resolve_span().begin.line));
        failed(error.without_diagnostic().to_string(), line)
    })
}

fn run(
    sources: &Sources,
    entry: &str,
    inputs: &Json,
    trigger_event: Option<&Json>,
    ctx: &FlowContext,
    loader: &Loader,
    counter: &Arc<Operations>,
) -> Stopped {
    let ast = match parse(sources, entry) {
        Ok(ast) => ast,
        Err(step) => return with_line(step),
    };
    let Some(inputs) = inputs.as_object() else {
        return with_line(failed("run inputs must be a JSON object".to_owned(), None));
    };
    let printer = LogPrinter { log: &ctx.log };
    // The top level runs with its own context, whose API calls fail before reaching the
    // handler: the run has no validated declaration yet, and an effect there would not be
    // journaled in order. The handler's context takes over for main.
    let refuse = TopLevelCalls(ENTRY_TOP_LEVEL);
    let top = FlowContext::new(&refuse);
    Module::with_temp_heap(|module| {
        let mut eval = Evaluator::new(&module);
        eval.set_print_handler(&printer);
        eval.set_loader(loader);
        let meter = match counter.instrument(&mut eval, &module) {
            Ok(meter) => meter,
            Err(error) => return with_line(failed(error.to_string(), None)),
        };

        // Stage: the module's top level, which declares the flow.
        eval.extra = Some(&top);
        let evaluated = eval.eval_module(ast, loader.globals);
        meter.settle(&eval);
        if let Err(error) = evaluated {
            return stopped(&top, counter, entry, &error);
        }
        *ctx.declaration.borrow_mut() = top.declaration.take();
        eval.extra = Some(ctx);
        if ctx.declaration.borrow().is_none() {
            return with_line(failed(NO_DECLARATION.to_owned(), None));
        }
        let Some(main) = module.get(MAIN) else {
            return with_line(failed(
                "flow() did not store its main function".to_owned(),
                None,
            ));
        };

        // Stage: main, with the inputs by name and `event` when main declares it.
        let heap = module.heap();
        let names = main_arguments(main, inputs.keys().map(String::as_str).collect());
        let named: Vec<(&str, Value)> = names
            .into_iter()
            .map(|name| {
                let value = match inputs.get(name) {
                    Some(value) => from_json(heap, value),
                    // Not an input: `event`, which a start() run fills with None.
                    None => trigger_event.map_or(Value::new_none(), |event| from_json(heap, event)),
                };
                (name, value)
            })
            .collect();
        let returned = eval.eval_function(main, &[], &named);
        meter.settle(&eval);
        match returned {
            Ok(value) => with_line(match interrupted(ctx) {
                Some(step) => step,
                None => match value.to_json_value() {
                    Ok(json) if too_deep(&json) => {
                        failed(format!("main returned a {}", too_deep_message()), None)
                    }
                    Ok(json) if larger_than(&json, MAX_VALUE_BYTES) => failed(
                        format!("main returned a {}", too_large_message("value")),
                        None,
                    ),
                    Ok(json) => Step::Done(json),
                    Err(error) => failed(
                        format!("main returned a value that is not data: {error}"),
                        None,
                    ),
                },
            }),
            Err(error) => stopped(ctx, counter, entry, &error),
        }
    })
}

/// The names `main` is called with, shared by evaluation and the declaration check: the inputs,
/// plus `event` when `main` accepts it beside them (whatever the trigger; a start() run passes
/// None).
fn main_arguments<'n>(main: Value, mut inputs: Vec<&'n str>) -> Vec<&'n str> {
    let takes_event = main.parameters_spec().is_some_and(|spec| {
        let mut names = inputs.clone();
        names.push("event");
        spec.can_fill_with_args(0, &names)
    });
    if takes_event && !inputs.contains(&"event") {
        inputs.push("event");
    }
    inputs
}

/// A step and where evaluation stopped (`Evaluation::line`, `Evaluation::place`).
struct Stopped {
    step: Step,
    line: Option<u32>,
    place: Option<Place>,
}

/// A step and the line it stopped at, taken from the failure.
fn with_line(step: Step) -> Stopped {
    let line = match &step {
        Step::Failed { line, .. } => *line,
        Step::Next(_) | Step::Done(_) => None,
    };
    Stopped {
        step,
        line,
        place: None,
    }
}

/// The step after evaluation stopped with an error: the context says why, never the text.
fn stopped(
    ctx: &FlowContext,
    counter: &Operations,
    entry: &str,
    error: &starlark::Error,
) -> Stopped {
    let line = error_line(error, entry);
    let step = stopped_step(ctx, counter, entry, error, line);
    let place = matches!(step, Step::Next(_))
        .then(|| call_place(error, entry, line))
        .flatten();
    Stopped { step, line, place }
}

/// Where the call that suspended evaluation is: its own span, else the entry's line.
fn call_place(error: &starlark::Error, entry: &str, line: Option<u32>) -> Option<Place> {
    match error.span() {
        Some(span) if span.filename() != entry => Some(Place {
            path: span.filename().to_owned(),
            line: line_of(span.resolve_span().begin.line),
        }),
        _ => line.map(|line| Place {
            path: String::new(),
            line,
        }),
    }
}

fn stopped_step(
    ctx: &FlowContext,
    counter: &Operations,
    entry: &str,
    error: &starlark::Error,
    line: Option<u32>,
) -> Step {
    if let Some(step) = interrupted(ctx) {
        return match step {
            Step::Failed { message, .. } => failed(message, line),
            step => step,
        };
    }
    if counter.exceeded() {
        return failed(counter.stop_message(), line);
    }
    let mut message = error.without_diagnostic().to_string();
    if let Some(span) = error.span().filter(|span| span.filename() != entry) {
        let line = line_of(span.resolve_span().begin.line);
        message = format!("{}:{line}: {message}", span.filename());
    }
    failed(message, line)
}

fn interrupted(ctx: &FlowContext) -> Option<Step> {
    match ctx.interrupt.borrow().as_ref()? {
        Interrupt::Suspended(call) => Some(Step::Next(call.clone())),
        Interrupt::Diverged(message) => Some(failed(message.clone(), None)),
    }
}

/// The 1-based line in the entry file nearest the error: its own span when it is in the entry,
/// else the innermost call-stack frame there (an error inside a loaded helper).
fn error_line(error: &starlark::Error, entry: &str) -> Option<u32> {
    if let Some(span) = error.span().filter(|span| span.filename() == entry) {
        return Some(line_of(span.resolve_span().begin.line));
    }
    error
        .call_stack()
        .frames
        .iter()
        .rev()
        .filter_map(|frame| frame.location.as_ref())
        .find(|span| span.filename() == entry)
        .map(|span| line_of(span.resolve_span().begin.line))
}

pub(crate) fn line_of(zero_based: usize) -> u32 {
    u32::try_from(zero_based.saturating_add(1)).unwrap_or(u32::MAX)
}

fn failed(message: String, line: Option<u32>) -> Step {
    Step::Failed { message, line }
}

/// The refusal of a value nested deeper than [`MAX_VALUE_DEPTH`].
pub(crate) fn too_deep_message() -> String {
    format!("value nested deeper than {MAX_VALUE_DEPTH} levels")
}

/// Whether `value` nests lists and dicts deeper than [`MAX_VALUE_DEPTH`] (a scalar is 0, `[1]`
/// is 1). Iterative: the value may be arbitrarily deep.
pub(crate) fn too_deep(value: &Json) -> bool {
    let mut pending = vec![(value, 0_usize)];
    while let Some((value, depth)) = pending.pop() {
        let children: Vec<&Json> = match value {
            Json::Array(items) => items.iter().collect(),
            Json::Object(fields) => fields.values().collect(),
            _ => continue,
        };
        let depth = depth.saturating_add(1);
        if depth > MAX_VALUE_DEPTH {
            return true;
        }
        pending.extend(children.into_iter().map(|child| (child, depth)));
    }
    false
}

/// Whether `value` serializes to more than `cap` bytes; stops writing at the cap.
pub(crate) fn larger_than(value: &impl Serialize, cap: usize) -> bool {
    /// Counts bytes and fails once past the cap, which ends serialization early.
    struct Counter {
        written: usize,
        cap: usize,
    }
    impl std::io::Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.written = self.written.saturating_add(bytes.len());
            if self.written > self.cap {
                return Err(std::io::Error::other("past the cap"));
            }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Counter { written: 0, cap };
    serde_json::to_writer(&mut counter, value).is_err()
}

/// The refusal of a value larger than [`MAX_VALUE_BYTES`] serialized.
pub(crate) fn too_large_message(what: &str) -> String {
    format!("{what} larger than {} MiB", MAX_VALUE_BYTES >> 20)
}

/// Whether any argument of `call` is [`too_deep`].
pub(crate) fn call_too_deep(call: &Call) -> bool {
    match &call.args {
        Json::Object(args) => args.values().any(too_deep),
        args => too_deep(args),
    }
}

pub(crate) fn sha256_hex(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

// ── Journal cap ────────────────────────────────────────────────────────

/// Counts the calls of one evaluation and refuses the one past the cap. Every call of a run is
/// journaled and replay starts from the top, so the count is the run's journal length.
struct Capped<'h> {
    inner: &'h dyn CallHandler,
    calls: Cell<usize>,
    cap: usize,
}

impl CallHandler for Capped<'_> {
    fn answer(&self, call: &Call) -> Answer {
        let position = self.calls.get();
        self.calls.set(position.saturating_add(1));
        if position >= self.cap {
            return Answer::Error(format!(
                "journal cap: a run may make at most {} calls",
                self.cap
            ));
        }
        // Raised at the call's line, before the handler, the journal or a reply sees it.
        if call_too_deep(call) {
            return Answer::Error(too_deep_message());
        }
        if larger_than(&call.args, MAX_VALUE_BYTES) {
            return Answer::Error(too_large_message("arguments"));
        }
        self.inner.answer(call)
    }
}

// ── Operation limit ────────────────────────────────────────────────────

/// The operation budget of one evaluation, shared by the entry's evaluator and the evaluators
/// of loaded files (their functions are compiled with the same hook).
///
/// Three things spend it: every statement executed (the evaluator's statement hook), every
/// `range()` by its length, and the evaluator's ticks (loop backedges and calls). Ranges and
/// ticks exist because the compiler drops `pass` and other no-op statements, so
/// `for i in range(10000000): pass` and comprehensions run no statement per iteration. Ticks
/// also bound reusing one range (`[0 for a in r for b in r if False]` is quadratic in one
/// range). Each evaluator's tick limit is the whole budget; the statement hook moves its ticks
/// into the shared count, so loops between statements pay there too. A loop that breaks
/// early still pays its whole range.
pub(crate) struct Operations {
    count: AtomicU64,
    limit: u64,
    exceeded: AtomicBool,
    /// Checked on every spend when set; passing it stops the work like the budget does.
    deadline: Option<Instant>,
    timed_out: AtomicBool,
}

impl Operations {
    pub(crate) fn new(limits: &Limits) -> Self {
        Self {
            count: AtomicU64::new(0),
            limit: limits.operations,
            exceeded: AtomicBool::new(false),
            deadline: limits.deadline,
            timed_out: AtomicBool::new(false),
        }
    }

    fn count(&self) -> u64 {
        self.count.load(Ordering::Relaxed)
    }

    /// Adds `operations` and reports whether the work must stop (budget or deadline).
    fn charge(&self, operations: u64) -> bool {
        let count = self
            .count
            .fetch_add(operations, Ordering::Relaxed)
            .saturating_add(operations);
        if count > self.limit {
            self.exceeded.store(true, Ordering::Relaxed);
        }
        if self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            self.timed_out.store(true, Ordering::Relaxed);
            self.exceeded.store(true, Ordering::Relaxed);
        }
        self.exceeded()
    }

    fn spend(&self, operations: u64) -> starlark::Result<()> {
        if self.charge(operations) {
            return Err(starlark::Error::new_other(anyhow::anyhow!(
                "{}",
                self.stop_message()
            )));
        }
        Ok(())
    }

    /// The failure message once the work stopped: the deadline or the budget.
    pub(crate) fn stop_message(&self) -> String {
        if self.timed_out.load(Ordering::Relaxed) {
            return "deadline: the work ran out of time before it finished".to_owned();
        }
        format!(
            "operation limit: the evaluation ran more than {} operations (statements, loop iterations, calls and range() items)",
            self.limit
        )
    }

    /// Whether the budget or the deadline stopped the work.
    pub(crate) fn exceeded(&self) -> bool {
        self.exceeded.load(Ordering::Relaxed)
    }

    /// Prepares a fresh evaluator: the statement hook (before anything compiles:
    /// instrumentation is compiled in), the tick limit, and the counting `range` in its module.
    /// Call [`Meter::settle`] once the evaluator stops, whether it failed or not.
    pub(crate) fn instrument<'v>(
        self: &Arc<Self>,
        eval: &mut Evaluator<'v, '_, '_>,
        module: &Module<'v>,
    ) -> anyhow::Result<Meter> {
        let meter = Meter {
            ops: Arc::clone(self),
            settled_ticks: Arc::new(AtomicU64::new(0)),
            // What is left of the shared budget: an evaluator that starts late gets less.
            tick_limit: self.limit.saturating_sub(self.count()).max(1),
        };
        // `before_stmt_for_dap` is starlark 0.14.3's only fallible statement hook (the crate
        // pins `=0.14.3`); the infallible `before_stmt` variant cannot stop evaluation.
        eval.before_stmt_for_dap(BeforeStmtFunc::from_dyn(Box::new(OperationHook {
            ops: Arc::clone(self),
            settled_ticks: Arc::clone(&meter.settled_ticks),
        })));
        eval.set_max_tick_count(meter.tick_limit)?;
        if let Some((_, real)) = RANGE.iter().find(|(name, _)| *name == "range") {
            // A module-level `range` shadows the builtin for this module's code only.
            module.set(
                "range",
                module.heap().alloc_simple(CountedRange {
                    ops: Arc::clone(self),
                    real,
                }),
            );
        }
        Ok(meter)
    }
}

/// One evaluator's share of an [`Operations`] budget. Its ticks (loop iterations and calls)
/// reach the shared count at each statement and finally at [`Meter::settle`]; without the
/// last step, a statement-free loop in a nested evaluation (a test's `run_flow`) would cost
/// the shared budget nothing.
pub(crate) struct Meter {
    ops: Arc<Operations>,
    settled_ticks: Arc<AtomicU64>,
    tick_limit: u64,
}

impl Meter {
    /// Charges the evaluator's remaining ticks, and notes whether its tick limit stopped it
    /// (starlark reports that as an opaque error without a position).
    pub(crate) fn settle(&self, eval: &Evaluator) {
        let ticks = eval.get_total_tick_count();
        let settled = self.settled_ticks.swap(ticks, Ordering::Relaxed);
        self.ops.charge(ticks.saturating_sub(settled));
        if ticks > self.tick_limit {
            self.ops.exceeded.store(true, Ordering::Relaxed);
        }
    }
}

/// The standard `range`, wrapped by [`CountedRange`].
static RANGE: LazyLock<Globals> = LazyLock::new(Globals::standard);

struct OperationHook {
    ops: Arc<Operations>,
    /// The evaluator's ticks already charged, shared with its [`Meter`].
    settled_ticks: Arc<AtomicU64>,
}

impl<'e> BeforeStmtFuncDyn<'e> for OperationHook {
    fn call<'v>(
        &mut self,
        _span: FileSpanRef,
        continued: bool,
        eval: &mut Evaluator<'v, '_, 'e>,
    ) -> starlark::Result<()> {
        let ticks = eval.get_total_tick_count();
        let new_ticks = ticks.saturating_sub(self.settled_ticks.swap(ticks, Ordering::Relaxed));
        // `continued` marks re-entering a statement after a call returned: not a new one.
        self.ops
            .spend(new_ticks.saturating_add(u64::from(!continued)))
    }
}

/// `range(...)` that spends its length from the evaluation's operation budget.
#[derive(Debug, ProvidesStaticType, Allocative, NoSerialize)]
struct CountedRange {
    #[allocative(skip)]
    ops: Arc<Operations>,
    real: FrozenValue,
}

impl std::fmt::Debug for Operations {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Operations({}/{})", self.count(), self.limit)
    }
}

impl std::fmt::Display for CountedRange {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "<built-in function range>")
    }
}

starlark_simple_value!(CountedRange);

#[starlark_value(type = "function")]
impl<'v> StarlarkValue<'v> for CountedRange {
    fn invoke(
        &self,
        _me: Value<'v>,
        args: &Arguments<'v, '_>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Value<'v>> {
        args.no_named_args()?;
        let positional: Vec<Value<'v>> = args.positions(eval.heap())?.collect();
        let range = eval.eval_function(self.real.to_value(), &positional, &[])?;
        let length = u64::try_from(range.length()?).unwrap_or_default();
        self.ops.spend(length)?;
        Ok(range)
    }
}

// ── print ──────────────────────────────────────────────────────────────

struct LogPrinter<'c> {
    log: &'c RefCell<Vec<String>>,
}

impl PrintHandler for LogPrinter<'_> {
    fn println(&self, text: &str) -> starlark::Result<()> {
        self.log.borrow_mut().push(text.to_owned());
        Ok(())
    }
}

// ── load() ─────────────────────────────────────────────────────────────

/// Resolves `load("lib.star", ...)` against the evaluation's sources. Paths are relative to the
/// project's flow directory and never leave it. Each file is evaluated once per evaluation;
/// API calls at a loaded file's top level are refused (they would not be journaled in order).
struct Loader<'s> {
    sources: &'s Sources,
    globals: &'s Globals,
    counter: &'s Arc<Operations>,
    log: &'s RefCell<Vec<String>>,
    frozen: RefCell<HashMap<String, FrozenModule>>,
    /// Files being evaluated, outermost first, to report load cycles.
    loading: RefCell<Vec<String>>,
    loads: RefCell<BTreeMap<String, String>>,
}

impl<'s> Loader<'s> {
    fn new(
        sources: &'s Sources,
        globals: &'s Globals,
        counter: &'s Arc<Operations>,
        log: &'s RefCell<Vec<String>>,
    ) -> Self {
        Self {
            sources,
            globals,
            counter,
            log,
            frozen: RefCell::new(HashMap::new()),
            loading: RefCell::new(Vec::new()),
            loads: RefCell::new(BTreeMap::new()),
        }
    }

    fn evaluate_file(&self, path: &str) -> anyhow::Result<FrozenModule> {
        let text = self
            .sources
            .get(path)
            .ok_or_else(|| anyhow::anyhow!("load: `{path}` does not exist in this project"))?;
        let ast = AstModule::parse(path, text.clone(), &dialect()).map_err(|e| e.into_anyhow())?;
        let refuse = TopLevelCalls(LOADED_TOP_LEVEL);
        let ctx = FlowContext::new(&refuse);
        let printer = LogPrinter { log: self.log };
        let frozen = Module::with_temp_heap(|module| {
            {
                let mut eval = Evaluator::new(&module);
                eval.extra = Some(&ctx);
                eval.set_print_handler(&printer);
                eval.set_loader(self);
                let meter = self.counter.instrument(&mut eval, &module)?;
                let evaluated = eval.eval_module(ast, self.globals);
                meter.settle(&eval);
                evaluated.map_err(|e| e.into_anyhow())?;
            }
            module
                .freeze_named(FrozenHeapName::User(Box::new(path.to_owned())))
                .map_err(|e| anyhow::anyhow!("load: freezing `{path}`: {e:?}"))
        })?;
        if ctx.declaration.borrow().is_some() {
            anyhow::bail!("load: `{path}` calls flow(); only the flow's own file declares it");
        }
        self.loads
            .borrow_mut()
            .insert(path.to_owned(), sha256_hex(text));
        Ok(frozen)
    }
}

impl FileLoader for Loader<'_> {
    fn load(&self, path: &str) -> starlark::Result<FrozenModule> {
        check_load_path(path).map_err(starlark::Error::new_other)?;
        if let Some(module) = self.frozen.borrow().get(path) {
            return Ok(module.clone());
        }
        if self.loading.borrow().iter().any(|open| open == path) {
            let mut cycle = self.loading.borrow().clone();
            cycle.push(path.to_owned());
            return Err(starlark::Error::new_other(anyhow::anyhow!(
                "load cycle: {}",
                cycle.join(" -> ")
            )));
        }
        self.loading.borrow_mut().push(path.to_owned());
        let result = self.evaluate_file(path);
        self.loading.borrow_mut().pop();
        let module = result.map_err(starlark::Error::new_other)?;
        self.frozen
            .borrow_mut()
            .insert(path.to_owned(), module.clone());
        Ok(module)
    }
}

/// Refuses paths outside the project's flow directory: absolute paths, `..`, empty or `.`
/// segments, backslashes and Starlark labels (`//pkg:file`, `@repo`).
pub(crate) fn check_load_path(path: &str) -> anyhow::Result<()> {
    let outside = path.is_empty()
        || path.starts_with('/')
        || path.starts_with('@')
        || path.contains('\\')
        || path.contains(':')
        || path
            .split('/')
            .any(|segment| segment.is_empty() || segment == "." || segment == "..");
    if outside {
        anyhow::bail!(
            "load: `{path}` is outside the project; load files by their path in the project's flow directory"
        );
    }
    if !path.ends_with(".star") {
        anyhow::bail!("load: `{path}` is not a .star file");
    }
    Ok(())
}

const ENTRY_TOP_LEVEL: &str =
    "API calls cannot run at the flow's top level; call them from main and its functions";
const LOADED_TOP_LEVEL: &str =
    "API calls cannot run at a loaded file's top level; call them from a function";

/// The handler of a top level (the entry's or a loaded file's): every call fails there.
struct TopLevelCalls(&'static str);

impl CallHandler for TopLevelCalls {
    fn answer(&self, _call: &Call) -> Answer {
        Answer::Error(self.0.to_owned())
    }
}

#[cfg(test)]
#[path = "evaluate_tests.rs"]
mod tests;
