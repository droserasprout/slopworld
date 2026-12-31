use std::collections::HashSet;

use super::*;
use crate::flows::api::globals;
use crate::flows::engine::MAX_TESTS;
use crate::flows::engine::fixtures::{DELIVER, DELIVER_TEST};
use serde_json::json;

const FLOW: &str = r#"
def main(wt: Worktree, n: int):
    print("start", wt.name)
    r = wt.rebase(onto="main")
    if not r.ok:
        fail("rebase: " + r.error)
    for i in range(n):
        notify.host("tick %d" % i, about=wt)
    return {"head": r.head, "n": n}

flow(name="t", on=start(), main=main)
"#;

fn run(test: &str) -> Vec<TestResult> {
    let sources = Sources::from([("t.star".to_owned(), FLOW.to_owned())]);
    run_tests(&sources, "t.star", "t_test.star", test, Limits::default()).expect("test file runs")
}

fn only(test: &str) -> TestResult {
    let mut results = run(test);
    assert_eq!(results.len(), 1, "{results:?}");
    results.remove(0)
}

#[test]
fn a_passing_test_records_the_flows_calls() {
    let result = only(
        r#"
def test_ok():
    r = run_flow(inputs={"wt": fake.worktree(), "n": 2}, script=[
        expect("worktree.rebase", ok=True, head="abc"),
        expect("notify.host"),
        expect("notify.host"),
    ])
    assert_eq(r.status, "done", msg=r.error)
    assert_eq(r.value, {"head": "abc", "n": 2})
    assert_eq(r.calls, ["worktree.rebase", "notify.host", "notify.host"])
    assert_eq(r.args[1]["about"], {"$ref": "worktree", "id": "w"})
    assert_eq(r.log, ["start w"])
    assert_eq(r.line, 0)
"#,
    );
    assert!(result.passed, "{}", result.message);
    assert_eq(&result, "test_ok", 3);
    assert_eq!(
        result.calls[0].outcome,
        Some(Outcome::Value(json!({"ok": true, "head": "abc"})))
    );
}

fn assert_eq(result: &TestResult, name: &str, calls: usize) {
    assert_eq!(result.name, name);
    assert_eq!(result.calls.len(), calls);
}

#[test]
fn a_failing_assertion_reports_its_line() {
    let result = only(
        "def test_wrong():\n    r = run_flow(inputs={\"wt\": fake.worktree(), \"n\": 0}, script=[])\n    assert_eq(r.status, \"done\")\n",
    );
    assert!(!result.passed);
    assert_eq!(result.line, Some(3));
    assert!(
        result.message.contains("\"waiting\" != \"done\""),
        "{}",
        result.message
    );
}

#[test]
fn statuses_cover_waiting_failed_and_diverged() {
    let result = only(
        r#"
def test_statuses():
    inputs = {"wt": fake.worktree(name="x"), "n": 1}
    waiting = run_flow(inputs=inputs)
    assert_eq(waiting.status, "waiting")
    assert_eq(waiting.calls, ["worktree.rebase"])
    assert_eq(waiting.line, 4)

    failed = run_flow(inputs=inputs, script=[expect("worktree.rebase", ok=False, error="conflict")])
    assert_eq(failed.status, "failed")
    assert_eq(failed.error, "rebase: conflict")
    assert_eq(failed.line, 6)

    raised = run_flow(inputs=inputs, script=[expect_error("worktree.rebase", "gone")])
    assert_eq(raised.status, "failed")
    assert_eq(raised.error, "worktree.rebase: gone")
"#,
    );
    assert!(result.passed, "{} at {:?}", result.message, result.line);
    // Calls of every run_flow in the test, the unanswered ones without outcome.
    assert_eq!(result.calls.len(), 3);
    assert_eq!(result.calls[0].outcome, None);
}

#[test]
fn every_test_runs_in_file_order_with_fresh_state() {
    let results = run(r#"
SEEN = []

def helper():
    pass

def test_b():
    SEEN.append(1)
    assert_eq(len(SEEN), 1)

def test_a():
    SEEN.append(1)
    assert_eq(len(SEEN), 1)
"#);
    let names: Vec<(&str, bool)> = results
        .iter()
        .map(|r| (r.name.as_str(), r.passed))
        .collect();
    assert_eq!(names, vec![("test_b", true), ("test_a", true)]);
}

#[test]
fn fakes_have_defaults_and_refuse_unknown_fields() {
    let results = run(r#"
def test_defaults():
    wt = fake.worktree(name="flows", cards=[fake.card(key="SW-9")])
    assert_eq(wt.id, "flows")
    assert_eq(wt.branch, "flows")
    assert_eq(wt.cards[0].key, "SW-9")
    assert_eq(wt.cards[0].title, "SW-9")
    assert_eq(fake.agent().name, "agent")
    assert_true(fake.task().ok)
    assert_eq(fake.event(kind="task.finished").kind, "task.finished")

def test_typo():
    fake.worktree(nmae="x")
"#);
    assert!(results[0].passed, "{}", results[0].message);
    assert!(!results[1].passed);
    assert!(
        results[1].message.contains("has no field `nmae`"),
        "{}",
        results[1].message
    );
    assert_eq!(results[1].line, Some(13));
}

#[test]
fn expect_takes_a_whole_value_or_fields_not_both() {
    let results = run(r#"
def test_both():
    expect("agent.attached", [], name="x")

def test_answer():
    r = run_flow(inputs={"wt": fake.worktree(), "n": 0}, script=[answer("land", "ship it")])
"#);
    assert!(!results[0].passed);
    assert!(
        results[0].message.contains("not both"),
        "{}",
        results[0].message
    );
    // answer() scripts an ask.host call, which this flow never makes.
    assert!(!results[1].passed);
    assert!(
        results[1].message.contains("expects ask.host"),
        "{}",
        results[1].message
    );
}

#[test]
fn a_broken_test_file_is_one_error() {
    let sources = Sources::from([("t.star".to_owned(), FLOW.to_owned())]);
    let syntax = run_tests(
        &sources,
        "t.star",
        "t_test.star",
        "def test_x(:\n",
        Limits::default(),
    );
    assert_eq!(syntax.unwrap_err().line, Some(1));
    let top = run_tests(
        &sources,
        "t.star",
        "t_test.star",
        "X = 1\nY = undefined_name\ndef test_x():\n    pass\n",
        Limits::default(),
    );
    top.unwrap_err();
}

#[test]
fn a_spinning_test_hits_the_operation_limit() {
    let result = only("def test_spin():\n    for i in range(100000000):\n        pass\n");
    assert!(!result.passed);
    assert!(
        result.message.contains("operation limit"),
        "{}",
        result.message
    );
}

#[test]
fn test_globals_extend_the_flow_globals() {
    let flow: HashSet<String> = globals().names().map(|n| n.as_str().to_owned()).collect();
    let test: HashSet<String> = test_globals()
        .names()
        .map(|n| n.as_str().to_owned())
        .collect();
    let missing: Vec<&String> = flow.difference(&test).collect();
    assert!(
        missing.is_empty(),
        "test files miss flow globals: {missing:?}"
    );
    for name in [
        "fake",
        "expect",
        "expect_error",
        "answer",
        "run_flow",
        "assert_eq",
        "assert_true",
    ] {
        assert!(test.contains(name), "{name}");
    }
}

#[test]
fn deliver_tests_pass() {
    let sources = Sources::from([("deliver.star".to_owned(), DELIVER.clone())]);
    let results = run_tests(
        &sources,
        "deliver.star",
        "deliver_test.star",
        DELIVER_TEST,
        Limits::default(),
    )
    .expect("runs");
    let names: Vec<&str> = results.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "test_land_after_approval",
            "test_rebase_conflict_sends_a_fix",
            "test_ai_review_asks_for_changes",
            "test_deploy_loop_then_land",
            "test_gives_up_after_6_rounds",
        ]
    );
    for result in &results {
        assert!(
            result.passed,
            "{}: {} at line {:?}",
            result.name, result.message, result.line
        );
    }
}

#[test]
fn a_broken_deliver_fails_its_tests_at_the_line() {
    // The flow forgets to send the fix after a conflict: the script diverges.
    let broken = DELIVER.replace(
        "            fix(agent, wt, \"%s: rebase on main conflicts\\n%s\" % (wt.name, rebase.error))\n",
        "",
    );
    assert_ne!(broken, *DELIVER);
    let sources = Sources::from([("deliver.star".to_owned(), broken)]);
    let results = run_tests(
        &sources,
        "deliver.star",
        "deliver_test.star",
        DELIVER_TEST,
        Limits::default(),
    )
    .expect("runs");
    let conflict = results
        .iter()
        .find(|r| r.name == "test_rebase_conflict_sends_a_fix")
        .expect("test");
    assert!(!conflict.passed);
    assert!(
        conflict
            .message
            .contains("run_flow diverged from its script at deliver.star:")
            && conflict.message.contains("expects task.send"),
        "{}",
        conflict.message
    );
}

#[test]
fn a_divergence_fails_the_test_even_when_the_result_is_ignored() {
    let result = only(
        "def test_ignored():\n    run_flow(inputs={\"wt\": fake.worktree(), \"n\": 0}, script=[expect(\"checks.run\", passed=True)])\n",
    );
    assert!(!result.passed);
    assert_eq!(result.line, Some(2), "the run_flow call");
    for part in [
        "at t.star:4",
        "expects checks.run as call 0",
        "the flow called worktree.rebase",
    ] {
        assert!(result.message.contains(part), "{part}: {}", result.message);
    }
}

#[test]
fn a_divergence_wins_over_later_assertions_and_keeps_the_status() {
    let result = only(
        r#"
def test_asserted():
    r = run_flow(inputs={"wt": fake.worktree(), "n": 0}, script=[answer("land")])
    assert_eq(r.status, "diverged")
    assert_true("expects ask.host" in r.error, msg=r.error)
    assert_eq(r.line, 4)
    assert_eq(r.status, "done")
"#,
    );
    assert!(!result.passed);
    assert_eq!(result.line, Some(3), "the run_flow call, not the assertion");
    assert!(
        result.message.contains("run_flow diverged") && result.message.contains("expects ask.host"),
        "{}",
        result.message
    );
}

#[test]
fn prints_are_captured_in_the_result() {
    let result = only("print(\"loading\")\n\ndef test_p():\n    print(\"in test\", 1)\n");
    assert!(result.passed, "{}", result.message);
    assert_eq!(
        result.output,
        vec!["loading".to_owned(), "in test 1".to_owned()]
    );
}

/// A flow that does quadratic, statement-free work: 10,000 loop iterations per run.
const SPIN: &str = "def main():\n    r = range(100)\n    return len([0 for a in r for b in r if False])\n\nflow(name=\"s\", on=start(), main=main)\n";

fn run_spin(test: &str, limits: Limits) -> Result<Vec<TestResult>, TestFileError> {
    let sources = Sources::from([("s.star".to_owned(), SPIN.to_owned())]);
    run_tests(&sources, "s.star", "s_test.star", test, limits)
}

#[test]
fn run_flow_in_a_loop_spends_the_files_one_budget() {
    let limits = Limits {
        operations: 50_000,
        ..Limits::default()
    };
    let test = "def test_loop():\n    for i in range(1000):\n        print(i)\n        run_flow()\n\ndef test_after():\n    pass\n";
    let results = run_spin(test, limits).expect("runs");
    assert_eq!(results.len(), 2);
    let (looping, after) = (&results[0], &results[1]);
    assert!(!looping.passed);
    assert!(
        looping.message.starts_with("operation limit"),
        "{}",
        looping.message
    );
    // About five runs of 10,000 iterations fit, not 1,000.
    assert!(looping.output.len() < 10, "{} runs", looping.output.len());
    // The next test finds the budget spent and does not run.
    assert!(!after.passed);
    assert!(
        after.message.starts_with("operation limit"),
        "{}",
        after.message
    );
}

#[test]
fn many_tests_share_the_budget_too() {
    let limits = Limits {
        operations: 50_000,
        ..Limits::default()
    };
    let test: String = (0..20)
        .map(|i| format!("def test_{i}():\n    assert_eq(run_flow().value, 0)\n\n"))
        .collect();
    let results = run_spin(&test, limits).expect("runs");
    let passed = results.iter().filter(|r| r.passed).count();
    assert!((1..10).contains(&passed), "{passed} of 20 passed");
    assert!(!results[19].passed);
}

#[test]
fn a_test_file_has_at_most_max_tests() {
    let test: String = (0..=MAX_TESTS)
        .map(|i| format!("def test_{i}():\n    pass\n"))
        .collect();
    let error = run_spin(&test, Limits::default()).unwrap_err();
    assert!(error.message.contains("at most 100"), "{}", error.message);
    let test: String = (0..MAX_TESTS)
        .map(|i| format!("def test_{i}():\n    pass\n"))
        .collect();
    assert_eq!(run_spin(&test, Limits::default()).unwrap().len(), MAX_TESTS);
}

#[test]
fn a_passed_deadline_stops_the_tests() {
    let limits = Limits {
        deadline: Some(std::time::Instant::now()),
        ..Limits::default()
    };
    let results = run_spin(
        "def test_a():\n    run_flow()\n\ndef test_b():\n    pass\n",
        limits,
    )
    .expect("runs");
    for result in &results {
        assert!(!result.passed);
        assert!(result.message.starts_with("deadline"), "{}", result.message);
    }
}

#[test]
fn oversized_values_fail_in_flow_tests_too() {
    let flow = "def main():\n    prompt(\"p\", text=\"x\" * 2000000)\n\nflow(name=\"b\", on=start(), main=main)\n";
    let sources = Sources::from([("b.star".to_owned(), flow.to_owned())]);
    let test = "def test_call():\n    r = run_flow(script=[expect(\"prompt\", \"t\")])\n    assert_eq(r.status, \"failed\")\n    assert_eq(r.error, \"prompt: arguments larger than 1 MiB\")\n    assert_eq(r.calls, [])\n\ndef test_expect():\n    expect(\"prompt\", \"x\" * 2000000)\n";
    let results = run_tests(&sources, "b.star", "b_test.star", test, Limits::default()).unwrap();
    assert!(results[0].passed, "{}", results[0].message);
    assert!(!results[1].passed);
    assert!(
        results[1]
            .message
            .contains("expect(\"prompt\"): the result larger than 1 MiB"),
        "{}",
        results[1].message
    );
}

const ITEMS_FLOW: &str = r#"
def main():
    a = ask.host(text="Clean up?", choices={"go": "Go"}, items=[
        item("logs", "Old logs", "3 GiB of logs", input="none"),
        item("cache", "Cache", checked=False, input="required"),
        item("tmp", "Temp files"),
    ])
    kept = []
    for row in a.items:
        if row.checked:
            kept.append(row.key + ("=" + row.text if row.text else ""))
    return kept

flow(name="items", on=start(), main=main)
"#;

fn run_items_all(test: &str) -> Vec<TestResult> {
    let sources = Sources::from([("items.star".to_owned(), ITEMS_FLOW.to_owned())]);
    run_tests(
        &sources,
        "items.star",
        "items_test.star",
        test,
        Limits::default(),
    )
    .expect("test file runs")
}

fn run_items(test: &str) -> TestResult {
    let mut results = run_items_all(test);
    assert_eq!(results.len(), 1, "{results:?}");
    results.remove(0)
}

#[test]
fn answer_items_pick_rows_and_leave_the_rest_at_their_defaults() {
    let results = run_items_all(
        r#"
def test_items():
    r = run_flow(script=[answer("go", items={"cache": "build only", "tmp": False})])
    assert_eq(r.status, "done", msg=r.error)
    assert_eq(r.value, ["logs", "cache=build only"])
    assert_eq(r.args[0]["items"][1], {"key": "cache", "label": "Cache", "description": "",
                                      "checked": False, "input": "required"})

def test_pairs_and_defaults():
    r = run_flow(script=[answer("go", items={"logs": [False, ""], "cache": [True, "all"]})])
    assert_eq(r.value, ["cache=all", "tmp"])
    r = run_flow(script=[answer("go")])
    assert_eq(r.value, ["logs", "tmp"])
"#,
    );
    assert_eq!(results.len(), 2);
    for result in results {
        assert!(result.passed, "{}: {}", result.name, result.message);
    }
}

#[test]
fn answer_items_the_inbox_would_refuse_diverge() {
    for (items, refusal) in [
        (r#"{"nope": True}"#, "has no item for"),
        (r#"{"cache": True}"#, "`cache` needs text"),
        (r#"{"logs": "why"}"#, "`logs` takes no text"),
    ] {
        let result = run_items(&format!(
            "def test_bad():\n    run_flow(script=[answer(\"go\", items={items})])\n"
        ));
        assert!(!result.passed, "{items}");
        assert!(
            result.message.contains("diverged") && result.message.contains(refusal),
            "{items}: {}",
            result.message
        );
    }
}

#[test]
fn item_rejects_an_unknown_input_rule() {
    let result = run_items("def test_bad_input():\n    item(\"a\", \"A\", input=\"sometimes\")\n");
    assert!(!result.passed);
    assert!(
        result.message.contains("none, optional or required"),
        "{}",
        result.message
    );
}

#[test]
fn an_ask_the_inbox_would_refuse_for_its_comment_fails_the_test() {
    let ask = |choices: &str, comment: &str| {
        timeouts(
            &format!(
                "    choices = {choices}\n    ask.host(text=\"Go?\", choices=choices, comment=\"{comment}\")"
            ),
            "    r = run_flow(script=[answer(\"go\")])\n    assert_eq(r.status, \"done\", msg=r.error)\n",
        )
    };
    let refused = ask(r#"{"go": "Go"}"#, "optional");
    assert!(
        !refused.passed && refused.message.contains("give it on a choice"),
        "{}",
        refused.message
    );
    let on_choice = ask(r#"{"go": choice("Go", comment="optional")}"#, "none");
    assert!(on_choice.passed, "{}", on_choice.message);
}

/// Runs `main` (its body) under one `test_it` with `test` as the body.
fn timeouts(main: &str, test: &str) -> TestResult {
    let flow = format!("def main():\n{main}\nflow(name=\"t\", on=start(), main=main)\n");
    let sources = Sources::from([("t.star".to_owned(), flow)]);
    let test = format!("def test_it():\n{test}");
    run_tests(&sources, "t.star", "t_test.star", &test, Limits::default())
        .expect("test file runs")
        .remove(0)
}

#[test]
fn on_timeout_is_recorded_only_when_the_script_gives_it() {
    let result = timeouts(
        r#"
    t = task.get("t1")
    w = worker.spawn(template="r", task="x")
    t.wait(timeout="1h")
    w.wait(timeout="1h")
    task.wait_finished(t, timeout="1h", on_timeout=None)
    wait_all([t, w], timeout="1h")
    t.wait(timeout="1h", on_timeout="return")
    wait_all([t], timeout="1h", on_timeout="return")
"#,
        r#"
    t = fake.task()
    r = run_flow(script=[
        expect("task.get", t),
        expect("worker.spawn", agent=fake.agent(), task=t),
        expect("task.wait", t),
        expect("task.wait", t),
        expect("task.wait", t),
        expect("wait_all", [t, t]),
        expect("task.wait", t),
        expect("wait_all", [t]),
    ])
    assert_eq(r.status, "done", msg=r.error)
    # A run from before the option has exactly these arguments in its journal.
    for i in [2, 3, 4]:
        assert_eq(r.args[i], {"task": "t1", "timeout": "1h"})
    assert_eq(sorted(r.args[5].keys()), ["of", "timeout"])
    assert_true("on_timeout" not in r.args[1])
    assert_eq(r.args[6], {"task": "t1", "timeout": "1h", "on_timeout": "return"})
    assert_eq(r.args[7]["on_timeout"], "return")
"#,
    );
    assert!(result.passed, "{} at {:?}", result.message, result.line);
}

#[test]
fn a_timeout_is_scripted_as_the_error_or_the_open_task_it_gives() {
    let result = timeouts(
        r#"
    t = task.get("t1")
    late = t.wait(timeout="1h", on_timeout="return")
    done, open = wait_all([t, late], timeout="30m", on_timeout="return")
    print(late.status, late.ok, late.error, done.ok, open.error)
    late.wait(timeout="5m")
"#,
        r#"
    r = run_flow(script=[
        expect("task.get", fake.task()),
        expect("task.wait", fake.task(ok=False, status="queued", error="timeout after 1h")),
        expect("wait_all", [fake.task(), fake.task(ok=False, status="working", error="timeout after 30m")]),
        expect_error("task.wait", "timeout after 5m"),
    ])
    assert_eq(r.log, ["queued False timeout after 1h True timeout after 30m"], msg=r.error)
    assert_eq((r.status, r.error), ("failed", "task.wait: timeout after 5m"))
"#,
    );
    assert!(result.passed, "{} at {:?}", result.message, result.line);
}

#[test]
fn another_on_timeout_is_refused_when_the_call_runs() {
    let result = timeouts(
        "    task.get(\"t1\").wait(timeout=\"1h\", on_timeout=\"fail\")\n",
        "    r = run_flow(script=[expect(\"task.get\", fake.task())])\n    assert_eq(r.status, \"failed\")\n    assert_true(\"on_timeout must be\" in r.error, r.error)\n",
    );
    assert!(result.passed, "{} at {:?}", result.message, result.line);
}
