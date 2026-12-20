//! Test data shared by the engine's tests: the spec's Deliver flow and its flow tests.
//!
//! `DELIVER` lives in the API contract's tests (`api/api_tests.rs`, a private module); it is read
//! from that file's text here so there is one copy. M7 turns Deliver into a shipped template.

use std::sync::LazyLock;

use serde_json::{Value as Json, json};

/// The Deliver flow, verbatim from the API contract's tests.
pub(crate) static DELIVER: LazyLock<String> = LazyLock::new(|| {
    let file = include_str!("../api/api_tests.rs");
    let start = "pub(crate) const DELIVER: &str = r#\"";
    let (_, rest) = file.split_once(start).expect("DELIVER in api_tests.rs");
    let (text, _) = rest.split_once("\"#;").expect("DELIVER ends");
    text.to_owned()
});

/// Flow tests for Deliver, one per path the spec's worked example takes.
pub(crate) const DELIVER_TEST: &str = r#"
WT = fake.worktree(name="flows", cards=[fake.card(key="SW-1")])
AGENT = fake.agent(name="slop-1")
INPUTS = {"worktree": WT, "agent": AGENT}

def review_round(verdict="approve", notes="looks fine", moved=True):
    """A clean rebase (checked when it moved) and an AI review with this verdict."""
    steps = [expect("worktree.rebase", ok=True, moved=moved)]
    if moved:
        steps.append(expect("checks.run", passed=True))
    return steps + [
        expect("prompt", "Review SW-1"),
        expect("worker.spawn", agent=fake.agent(name="reviewer"), task=fake.task(id="t-review")),
        expect("worker.result", verdict=verdict, notes=notes),
    ]

def to_review():
    return [expect("card.update", [fake.card(key="SW-1", column="review")])]

def land(deployed=False):
    status = "flows" if deployed else ""
    steps = [expect("host.run", ok=True, stdout=status)]
    if deployed:
        steps.append(expect("host.run", ok=True))
    return steps + [expect("worktree.land", ok=True, head="def")]

def test_land_after_approval():
    r = run_flow(inputs=INPUTS, script=review_round() + to_review() + [answer("land")] + land())
    assert_eq(r.status, "done", msg=r.error)
    assert_true(r.value.ok)
    assert_eq(r.calls, ["worktree.rebase", "checks.run", "prompt", "worker.spawn", "worker.result",
                        "card.update", "ask.host", "host.run", "worktree.land"])
    assert_eq(r.args[0], {"worktree": "flows", "onto": "main"})
    assert_eq(r.args[5]["column"], "review")
    assert_eq(r.args[7]["args"], ["status"])

def test_rebase_conflict_sends_a_fix():
    r = run_flow(inputs=INPUTS, script=[
        expect("worktree.rebase", ok=False, error="conflict in web/src/a.ts"),
        expect("task.send", ok=True),
    ])
    assert_eq(r.status, "waiting")
    assert_eq(r.calls, ["worktree.rebase", "task.send", "worktree.rebase"])
    fix = r.args[1]
    assert_eq(fix["to"], {"$ref": "agent", "id": "slop-1", "name": "slop-1"})
    assert_true(fix["wait"])
    assert_eq(fix["timeout"], "8h")
    assert_true("conflict in web/src/a.ts" in fix["text"], msg=fix["text"])

def test_ai_review_asks_for_changes():
    r = run_flow(inputs=INPUTS, script=review_round(verdict="changes", notes="rename the button", moved=False) + [
        expect("task.send", ok=True),
    ])
    assert_eq(r.status, "waiting")
    assert_eq(r.calls, ["worktree.rebase", "prompt", "worker.spawn", "worker.result", "task.send", "worktree.rebase"])
    assert_eq(r.args[2]["template"], "claude-reviewer")
    assert_eq(r.args[4]["text"], "AI review asks for changes:\nrename the button")

def test_deploy_loop_then_land():
    script = review_round() + to_review() + [
        answer("deploy"),
        expect("host.run", ok=True),
        answer("deploy"),
        expect("host.run", ok=True),
        answer("land"),
    ] + land(deployed=True)
    r = run_flow(inputs=INPUTS, script=script)
    assert_eq(r.status, "done", msg=r.error)
    runs = [args["args"] for args in r.args if "command" in args]
    assert_eq(runs, [["flows"], ["flows"], ["status"], ["main"]])
    assert_eq(len([c for c in r.calls if c == "ask.host"]), 3)

def test_gives_up_after_6_rounds():
    script = []
    for _ in range(6):
        script += [expect("worktree.rebase", ok=False, error="conflict"), expect("task.send", ok=True)]
    r = run_flow(inputs=INPUTS, script=script + [expect("card.update", [])])
    assert_eq(r.status, "failed")
    assert_eq(r.error, "gave up after 6 rounds")
    assert_eq(r.calls[-1], "card.update")
    assert_eq(r.args[-1]["column"], "blocked")
    assert_eq(r.args[-1]["comment"], "Deliver gave up after 6 rounds.")
    assert_eq(len(r.calls), 13)
"#;

/// Deliver's inputs as a run stores them: resolved typed values.
pub(crate) fn deliver_inputs() -> Json {
    json!({
        "worktree": {"$type": "Worktree", "id": "w1", "name": "flows", "project": "p",
                     "branch": "flows", "base": "main", "head": "abc",
                     "cards": [{"$type": "Card", "id": "c1", "key": "SW-1", "title": "t",
                                "column": "in_progress", "labels": [], "project": "p"}]},
        "agent": {"$type": "Agent", "id": "a1", "name": "slop-1"},
    })
}
