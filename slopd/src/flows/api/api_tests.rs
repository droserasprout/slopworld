//! Contract tests: the worked example typechecks, typos and wrong argument types are caught
//! before a run, and a scripted handler drives evaluation through typed results.

use std::cell::RefCell;

use serde_json::{Value as Json, json};
use starlark::environment::Module;
use starlark::eval::Evaluator;
use starlark::syntax::AstModule;
use starlark::typing::AstModuleTypecheck;

use super::call::{Answer, Call, CallHandler, FlowContext, Interrupt};
use super::decl::{MAIN, ParamKind, TriggerSpec};
use super::{dialect, globals};

/// The spec's worked example (priv/notes/plan-flows.md), adapted only where the spec's names
/// were provisional: `param.worktree()`, `param.agent(default=)`, `choice(...)`.
pub(crate) const DELIVER: &str = r#"
def fix(agent: Agent, wt: Worktree, text: str):
    # Done only on a head that passed the checks; the gate sends failures back itself.
    task.send(to=agent, link=wt, text=text, wait=True, timeout="8h")

def review(wt: Worktree, ai: typing.Any) -> Answer:
    for _ in range(20):
        you = ask.host(
            about=wt,
            text="%s: %s\nAI review: %s" % (wt.name, ", ".join([c.key for c in wt.cards]), ai.notes),
            choices={
                "deploy": "Deploy to demo VM",
                "changes": choice("Request changes", comment="required"),
                "land": "Land",
            },
        )
        if you.choice != "deploy":
            return you
        host.run("vm-live", [wt.name])
    fail("no decision after 20 asks")
    return you

def deliver(worktree: Worktree, agent: Agent):
    wt, cards = worktree, worktree.cards
    for round in range(6):
        rebase = wt.rebase(onto="main")
        if not rebase.ok:
            fix(agent, wt, "%s: rebase on main conflicts\n%s" % (wt.name, rebase.error))
            continue

        c = checks.run(wt) if rebase.moved else None
        if c and not c.passed:
            fix(agent, wt, "%s: checks failed\n%s" % (wt.name, c.summary))
            continue

        ai = worker.spawn(
            template="claude-reviewer",
            worktree=wt,
            one_shot=True,
            task=prompt("review-worktree", cards=cards),
            result={"verdict": ["approve", "changes"], "notes": "text"},
        ).result(timeout="1h")
        if ai.verdict == "changes":
            fix(agent, wt, "AI review asks for changes:\n" + ai.notes)
            continue

        card.update(cards, column="review", assignee="host")
        you = review(wt, ai)
        if you.choice == "land":
            if wt.name in host.run("vm-live", ["status"]).stdout:
                host.run("vm-live", ["main"])
            return wt.land()

        card.update(cards, column="in_progress", assignee=agent)
        fix(agent, wt, "Changes requested:\n" + you.comment)

    card.update(cards, column="blocked", assignee="host", comment="Deliver gave up after 6 rounds.")
    fail("gave up after 6 rounds")

flow(
    name="Deliver",
    on=start(),
    inputs={"worktree": param.worktree(), "agent": param.agent(default="attached")},
    key="worktree",
    main=deliver,
)
"#;

fn typecheck(source: &str) -> Vec<String> {
    let ast = AstModule::parse("flow.star", source.to_owned(), &dialect()).expect("parses");
    let (errors, ..) = ast.typecheck(&globals(), &Default::default());
    errors
        .into_iter()
        .map(|error| error.without_diagnostic().to_string())
        .collect()
}

#[test]
fn worked_example_typechecks() {
    assert_eq!(typecheck(DELIVER), Vec::<String>::new());
}

#[test]
fn typecheck_catches_attribute_typos_on_typed_results() {
    let cases = [
        "def f(wt: Worktree):\n    return wt.nmae\n",
        "def f(wt: Worktree):\n    return checks.run(wt).pased\n",
        "def f(wt: Worktree):\n    return wt.rebase().mooved\n",
        "def f():\n    return ask.host(text='x', choices={'a': 'A'}).choise\n",
        "def f(wt: Worktree):\n    return wt.cards[0].colum\n",
        "def f():\n    return worker.spawn(template='t', task='x').tsk\n",
    ];
    for source in cases {
        assert_eq!(typecheck(source).len(), 1, "{source}");
    }
}

#[test]
fn a_prompt_or_child_flow_may_take_a_variable_called_name() {
    let source =
        "def f():\n    prompt('greet', name='ann')\n    flows.start('child', name='bob')\n";
    assert_eq!(typecheck(source), Vec::<String>::new());
}

#[test]
fn typecheck_catches_wrong_arguments() {
    let cases = [
        "def f(a: Agent):\n    task.send(to=a, text=1)\n",
        "def f(wt: Worktree):\n    checks.run(wt, 3)\n",
        "def f():\n    card.update(42, column='review')\n",
        "def f():\n    worker.spawn(template='t')\n",
        "def f(wt: Worktree):\n    wt.land(onto='main')\n",
        "def f():\n    unknown_call()\n",
    ];
    for source in cases {
        assert!(!typecheck(source).is_empty(), "{source}");
    }
}

/// Answers from a list of recorded results in order, then suspends.
struct Script {
    results: Vec<(String, Json)>,
    calls: RefCell<Vec<Call>>,
}

impl CallHandler for Script {
    fn answer(&self, call: &Call) -> Answer {
        let mut calls = self.calls.borrow_mut();
        let position = calls.len();
        calls.push(call.clone());
        match self.results.get(position) {
            Some((name, _)) if *name != call.name => {
                Answer::Diverged(format!("expected {name}, got {}", call.name))
            }
            Some((_, value)) => Answer::Value(value.clone()),
            None => Answer::Pending,
        }
    }
}

fn evaluate(
    source: &str,
    inputs: &Json,
    script: &Script,
) -> (Result<Json, String>, Option<Interrupt>) {
    let ast = AstModule::parse("flow.star", source.to_owned(), &dialect()).expect("parses");
    let ctx = FlowContext::new(script);
    let globals = globals();
    Module::with_temp_heap(|module| {
        let mut eval = Evaluator::new(&module);
        eval.extra = Some(&ctx);
        eval.eval_module(ast, &globals).expect("top level runs");
        let main = module.get(MAIN).expect("flow() stores main");
        let heap = module.heap();
        let named: Vec<(&str, starlark::values::Value)> = inputs
            .as_object()
            .expect("inputs object")
            .iter()
            .map(|(key, value)| (key.as_str(), super::values::from_json(heap, value)))
            .collect();
        let result = eval.eval_function(main, &[], &named);
        let outcome = result
            .map(|value| value.to_json_value().unwrap_or(Json::Null))
            .map_err(|e| e.to_string());
        (outcome, ctx.interrupt.borrow().clone())
    })
}

fn deliver_inputs() -> Json {
    json!({
        "worktree": {"$type": "Worktree", "id": "w1", "name": "flows", "project": "p", "branch": "flows",
                     "base": "main", "head": "abc", "cards": [{"$type": "Card", "id": "c1", "key": "SW-1",
                     "title": "t", "column": "in_progress", "column_name": "In progress", "labels": [], "project": "p"}]},
        "agent": {"$type": "Agent", "id": "a1", "name": "slop-1"},
    })
}

#[test]
fn declaration_is_read_from_the_top_level() {
    let script = Script {
        results: Vec::new(),
        calls: RefCell::new(Vec::new()),
    };
    let ast = AstModule::parse("flow.star", DELIVER.to_owned(), &dialect()).expect("parses");
    let ctx = FlowContext::new(&script);
    let globals = globals();
    Module::with_temp_heap(|module| {
        let mut eval = Evaluator::new(&module);
        eval.extra = Some(&ctx);
        eval.eval_module(ast, &globals).expect("top level runs");
    });
    let decl = ctx.declaration.borrow().clone().expect("declared");
    assert_eq!(decl.name, "Deliver");
    assert_eq!(decl.triggers, vec![TriggerSpec::Start]);
    assert_eq!(decl.key.as_deref(), Some("worktree"));
    assert_eq!(decl.inputs[0].1.kind, ParamKind::Worktree);
    assert_eq!(decl.inputs[1].1.default, Some(json!("attached")));
}

#[test]
fn first_unrecorded_call_suspends_with_reference_arguments() {
    let script = Script {
        results: Vec::new(),
        calls: RefCell::new(Vec::new()),
    };
    let (outcome, interrupt) = evaluate(DELIVER, &deliver_inputs(), &script);
    outcome.unwrap_err();
    let Some(Interrupt::Suspended(call)) = interrupt else {
        panic!("suspended")
    };
    assert_eq!(call.name, "worktree.rebase");
    assert_eq!(call.args, json!({"worktree": "w1", "onto": "main"}));
}

#[test]
fn recorded_results_decode_typed_and_reach_the_next_call() {
    let script = Script {
        results: vec![
            (
                "worktree.rebase".into(),
                json!({"ok": false, "moved": false, "error": "conflict in a.rs", "head": "abc"}),
            ),
            (
                "task.send".into(),
                json!({"id": "t1", "status": "done", "sender": "flow:Deliver#1", "recipient": "slop-1", "ok": true, "fields": {}}),
            ),
        ],
        calls: RefCell::new(Vec::new()),
    };
    let (_, interrupt) = evaluate(DELIVER, &deliver_inputs(), &script);
    let calls = script.calls.borrow();
    assert_eq!(calls[1].name, "task.send");
    assert_eq!(
        calls[1].args["to"],
        json!({"$ref": "agent", "id": "a1", "name": "slop-1"})
    );
    assert_eq!(
        calls[1].args["link"],
        json!({"$ref": "worktree", "id": "w1"})
    );
    assert!(
        calls[1].args["text"]
            .as_str()
            .unwrap_or_default()
            .contains("conflict in a.rs")
    );
    // Round two: the next rebase is the first unrecorded call.
    assert!(
        matches!(interrupt, Some(Interrupt::Suspended(Call { ref name, .. })) if name == "worktree.rebase")
    );
}

#[test]
fn a_tasks_error_is_a_string_and_old_journals_read_it_as_empty() {
    assert!(typecheck("def f():\n    e: str = task.get('t1').error\n    return e\n").is_empty());
    assert_eq!(
        typecheck("def f():\n    return task.get('t1').eror\n").len(),
        1
    );
    let source = "def main():\n    a = task.get(\"t1\")\n    b = task.get(\"t2\")\n    return [a.ok, a.error, b.ok, b.error]\n\nflow(name=\"T\", on=start(), main=main)\n";
    let task = |id: &str| json!({"$type": "Task", "id": id, "status": "done", "sender": "host", "recipient": "a", "fields": {}});
    let mut old = task("t1");
    old["ok"] = json!(true);
    let mut failed = task("t2");
    failed["ok"] = json!(false);
    failed["error"] = json!("checks failed after 3 attempts");
    let script = Script {
        // A journal written before `error` existed, then one with it.
        results: vec![("task.get".into(), old), ("task.get".into(), failed)],
        calls: RefCell::new(Vec::new()),
    };
    let (value, _) = evaluate(source, &json!({}), &script);
    assert_eq!(
        value.expect("ran"),
        json!([true, "", false, "checks failed after 3 attempts"])
    );
    // Encoding keeps the field, so a journal written now reads it back.
    let encoded = serde_json::to_value(super::values::Task {
        error: "cancelled".into(),
        ..super::values::Task::default()
    })
    .expect("encodes");
    assert_eq!(encoded["error"], "cancelled");
}

#[test]
fn divergence_is_reported_through_the_context() {
    let script = Script {
        results: vec![("checks.run".into(), json!({}))],
        calls: RefCell::new(Vec::new()),
    };
    let (_, interrupt) = evaluate(DELIVER, &deliver_inputs(), &script);
    assert!(matches!(interrupt, Some(Interrupt::Diverged(_))));
}
