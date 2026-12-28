use serde_json::json;

use super::*;
use crate::flows::api::call::Call;
use crate::flows::engine::MAX_VALUE_BYTES;
use crate::flows::engine::fixtures::{DELIVER, deliver_inputs};

/// The child of every isolated evaluation in unit tests (see `child_command`). Run directly,
/// it does nothing.
#[test]
fn flows_eval_child() {
    if std::env::var_os(CHILD_ENV).is_none() {
        return;
    }
    let served = serve();
    // Exit before the harness reports: the reply is the child's only result.
    std::process::exit(i32::from(served.is_err()));
}

fn request<'a>(text: &'a str, test_text: Option<&'a str>, others: &'a Sources) -> CheckRequest<'a> {
    CheckRequest {
        path: "f.star",
        text,
        test_text,
        run_tests: test_text.is_some(),
        others,
    }
}

const FLOW: &str = "def main():\n    return 1\n\nflow(name=\"m\", on=start(), main=main)\n";

#[tokio::test]
async fn a_check_runs_in_a_child_and_matches_the_in_process_pipeline() {
    let others = Sources::new();
    let test = "def test_one():\n    assert_eq(run_flow().value, 1)\n";
    let isolated = check_isolated(
        &request(FLOW, Some(test), &others),
        &check::NoWorkspaceChecks,
    )
    .await;
    let local = check::check(
        &request(FLOW, Some(test), &others),
        &check::NoWorkspaceChecks,
    );
    assert_eq!(isolated.diagnostics, local.diagnostics);
    assert_eq!(isolated.tests, local.tests);
    assert_eq!(isolated.summary, local.summary);
    assert!(isolated.summary.valid, "{:?}", isolated.diagnostics);
    assert_eq!(isolated.tests.len(), 1);
}

#[tokio::test]
async fn a_huge_repetition_in_checked_text_fails_the_check_cleanly() {
    let others = Sources::new();
    let text = format!("X = [0] * 2000000000\n{FLOW}");
    let report = check_isolated(&request(&text, None, &others), &check::NoWorkspaceChecks).await;
    assert_eq!(report.diagnostics.len(), 1, "{:?}", report.diagnostics);
    let diagnostic = &report.diagnostics[0];
    assert_eq!(
        (
            diagnostic.severity,
            diagnostic.code.as_str(),
            diagnostic.path.as_str()
        ),
        (Severity::Error, "evaluation-limit", "f.star")
    );
    assert!(
        diagnostic.message.starts_with(LIMIT_MESSAGE),
        "{}",
        diagnostic.message
    );
    assert!(
        diagnostic
            .message
            .contains("memory allocation of 16000000000 bytes failed"),
        "{}",
        diagnostic.message
    );
    assert!(!report.summary.valid);
    assert_eq!(report.summary.hash, crate::digest::sha256_hex(&text));
}

#[tokio::test]
async fn a_huge_repetition_in_a_test_fails_the_tests_and_keeps_the_check() {
    let others = Sources::new();
    let test = "def test_big():\n    x = [0] * 2000000000\n";
    let report = check_isolated(
        &request(FLOW, Some(test), &others),
        &check::NoWorkspaceChecks,
    )
    .await;
    let errors: Vec<&Diagnostic> = report
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .collect();
    assert_eq!(errors.len(), 1, "{:?}", report.diagnostics);
    assert_eq!(
        (
            errors[0].stage,
            errors[0].code.as_str(),
            errors[0].path.as_str()
        ),
        (Stage::Test, "test-file", "f_test.star")
    );
    assert!(
        errors[0].message.starts_with(LIMIT_MESSAGE),
        "{}",
        errors[0].message
    );
    // The check stages ran in their own child and still report the declaration.
    assert_eq!(report.summary.title, "m");
    assert!(!report.summary.valid);
}

#[tokio::test]
async fn a_child_past_its_deadline_is_killed() {
    // Each count() scans 100 MB in one operation, far below the operation budget.
    let sources = Sources::from([("f.star".to_owned(), FLOW.to_owned())]);
    let asked = EvalRequest::Tests {
        sources,
        entry: "f.star".to_owned(),
        test_path: "f_test.star".to_owned(),
        test_text: "def test_slow():\n    s = \"a\" * 100000000\n    for i in range(100000):\n        s.count(\"b\")\n".to_owned(),
    };
    let slots = Semaphore::new(1);
    let started = std::time::Instant::now();
    let failure = runner(&slots, Duration::from_secs(1))
        .run(&asked)
        .await
        .unwrap_err();
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(
        failure,
        ChildFailure::TimedOut(format!("{LIMIT_MESSAGE}: no result within 1 s"))
    );
    assert_eq!(slots.available_permits(), 1, "the slot is returned");
}

#[tokio::test]
async fn a_step_runs_in_a_child_and_an_over_limit_step_fails() {
    let sources = Sources::from([("deliver.star".to_owned(), DELIVER.clone())]);
    let evaluation = evaluate_isolated(&sources, "deliver.star", &deliver_inputs(), None, &[])
        .await
        .unwrap();
    let Step::Next(call) = &evaluation.step else {
        panic!("{:?}", evaluation.step)
    };
    assert_eq!(call.name, "worktree.rebase");
    assert_eq!(
        evaluation.declaration.map(|d| d.name).as_deref(),
        Some("Deliver")
    );

    // The journal travels to the child: the rebase is answered there.
    let journal = vec![JournalEntry {
        idx: 0,
        call: call.clone(),
        state: JournalState::Finished,
        outcome: Some(Outcome::Value(json!({"ok": true, "moved": false}))),
        place: evaluation.place.clone(),
        started_ms: 1,
        finished_ms: Some(2),
    }];
    let next = evaluate_isolated(&sources, "deliver.star", &deliver_inputs(), None, &journal)
        .await
        .unwrap();
    assert_eq!(next.calls, 2, "{:?}", next.step);

    let big = Sources::from([(
        "f.star".to_owned(),
        "def main():\n    return len([0] * 2000000000)\n\nflow(name=\"m\", on=start(), main=main)\n"
            .to_owned(),
    )]);
    let evaluation = evaluate_isolated(&big, "f.star", &json!({}), None, &[])
        .await
        .expect("an over-limit step is evaluated: it failed");
    let Step::Failed { message, line } = &evaluation.step else {
        panic!("{:?}", evaluation.step)
    };
    assert!(message.starts_with(LIMIT_MESSAGE), "{message}");
    assert_eq!(*line, None);
}

fn runner(slots: &Semaphore, deadline: Duration) -> Runner<'_> {
    Runner {
        slots,
        deadline,
        program: own_binary(),
    }
}

#[tokio::test]
async fn children_wait_for_a_slot_and_a_check_past_the_wait_is_busy() {
    assert!((1..=4).contains(&max_children()));
    let slots = Semaphore::new(1);
    let others = Sources::new();
    let held = slots.acquire().await.unwrap();
    let started = std::time::Instant::now();
    let report = check_with(
        &runner(&slots, Duration::from_millis(300)),
        &request(FLOW, None, &others),
        &check::NoWorkspaceChecks,
    )
    .await;
    assert!(started.elapsed() >= Duration::from_millis(300));
    assert_eq!(report.diagnostics.len(), 1, "{:?}", report.diagnostics);
    assert_eq!(
        (
            report.diagnostics[0].code.as_str(),
            report.diagnostics[0].message.as_str()
        ),
        ("evaluation-unavailable", BUSY_MESSAGE)
    );
    assert!(!report.summary.valid);

    // A step finds the host busy too: not evaluated, so not failed.
    let sources = Sources::from([("f.star".to_owned(), FLOW.to_owned())]);
    let step = step_with(
        &runner(&slots, Duration::from_millis(100)),
        &sources,
        "f.star",
        &json!({}),
        None,
        &[],
    )
    .await;
    assert_eq!(step.unwrap_err(), EvalUnavailable(BUSY_MESSAGE.to_owned()));

    // A slot freed while waiting is taken.
    let waiting = runner(&slots, Duration::from_secs(60));
    let asked = request(FLOW, None, &others);
    let check = check_with(&waiting, &asked, &check::NoWorkspaceChecks);
    let release = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        drop(held);
    };
    let (report, ()) = tokio::join!(check, release);
    assert!(report.summary.valid, "{:?}", report.diagnostics);
}

#[tokio::test]
async fn a_child_that_cannot_start_is_unavailable_not_a_limit() {
    let slots = Semaphore::new(1);
    let missing = Runner {
        slots: &slots,
        deadline: Duration::from_secs(60),
        program: PathBuf::from("/nonexistent/slopd"),
    };
    let sources = Sources::from([("f.star".to_owned(), FLOW.to_owned())]);
    let step = step_with(&missing, &sources, "f.star", &json!({}), None, &[]).await;
    let EvalUnavailable(message) = step.unwrap_err();
    assert!(
        message.starts_with("running the evaluation process"),
        "{message}"
    );

    let others = Sources::new();
    let report = check_with(
        &missing,
        &request(FLOW, None, &others),
        &check::NoWorkspaceChecks,
    )
    .await;
    assert_eq!(report.diagnostics[0].code, "evaluation-unavailable");
    assert!(
        report.diagnostics[0]
            .message
            .starts_with("evaluation unavailable, try again: running the evaluation process"),
        "{}",
        report.diagnostics[0].message
    );
    assert_eq!(slots.available_permits(), 1);
}

#[tokio::test]
async fn a_child_limits_itself_and_dumps_no_core() {
    let slots = Semaphore::new(1);
    let reply = runner(&slots, EVAL_DEADLINE)
        .run(&EvalRequest::Limits)
        .await
        .unwrap();
    let EvalReply::Limits(limits) = reply else {
        panic!("{reply:?}")
    };
    assert_eq!(
        limits,
        vec![
            ("as".to_owned(), EVAL_MEMORY, EVAL_MEMORY),
            ("cpu".to_owned(), EVAL_CPU_SECONDS, EVAL_CPU_SECONDS + 1),
            ("core".to_owned(), 0, 0),
        ]
    );
}

/// `[[[...]]]` nested `levels` deep, as Starlark.
fn nest(levels: usize) -> String {
    format!("x = []\n    for i in range({levels}):\n        x = [x]")
}

fn deep_json(levels: usize) -> Json {
    (0..levels).fold(json!([]), |inner, _| json!([inner]))
}

#[tokio::test]
async fn a_deep_value_in_a_step_fails_the_step_at_its_line() {
    let returned = format!(
        "def main():\n    {}\n    return x\n\nflow(name=\"m\", on=start(), main=main)\n",
        nest(130)
    );
    let passed = format!(
        "def main():\n    {}\n    prompt(\"p\", deep=x)\n\nflow(name=\"m\", on=start(), main=main)\n",
        nest(130)
    );
    for (text, message, line) in [
        (
            returned,
            "main returned a value nested deeper than 64 levels",
            None,
        ),
        (passed, "value nested deeper than 64 levels", Some(5)),
    ] {
        let sources = Sources::from([("f.star".to_owned(), text)]);
        let evaluation = evaluate_isolated(&sources, "f.star", &json!({}), None, &[])
            .await
            .expect("evaluated, not unavailable");
        let Step::Failed {
            message: got,
            line: got_line,
        } = &evaluation.step
        else {
            panic!("{:?}", evaluation.step)
        };
        assert!(got.ends_with(message), "{got}");
        assert_eq!(*got_line, line, "{got}");
    }
    // 64 levels are fine.
    let fine = format!(
        "def main():\n    {}\n    return x\n\nflow(name=\"m\", on=start(), main=main)\n",
        nest(63)
    );
    let sources = Sources::from([("f.star".to_owned(), fine)]);
    let evaluation = evaluate_isolated(&sources, "f.star", &json!({}), None, &[])
        .await
        .unwrap();
    assert_eq!(evaluation.step, Step::Done(deep_json(63)));
}

#[tokio::test]
async fn deep_values_in_checked_text_and_tests_report_their_cause() {
    let others = Sources::new();
    let deep_literal = format!("[{}]", "[".repeat(130) + &"]".repeat(130));
    let text = format!(
        "def main():\n    prompt(\"p\", deep={deep_literal})\n\nflow(name=\"m\", on=start(), main=main)\n"
    );
    let report = check_isolated(&request(&text, None, &others), &check::NoWorkspaceChecks).await;
    assert!(
        !report
            .diagnostics
            .iter()
            .any(|d| d.code.starts_with("evaluation-")),
        "{:?}",
        report.diagnostics
    );
    assert_eq!(report.summary.title, "m");

    let test = format!(
        "def test_args():\n    {}\n    run_flow(script=[expect(\"prompt\", x)])\n\ndef test_flow():\n    r = run_flow(script=[expect(\"prompt\", \"text\")])\n    assert_eq(r.status, \"failed\")\n    assert_eq(r.error, \"prompt: value nested deeper than 64 levels\")\n    assert_eq(r.line, 5)\n",
        nest(130)
    );
    let flow = "def main():\n    x = []\n    for i in range(130):\n        x = [x]\n    prompt(\"p\", deep=x)\n\nflow(name=\"m\", on=start(), main=main)\n";
    let report = check_isolated(
        &request(flow, Some(&test), &others),
        &check::NoWorkspaceChecks,
    )
    .await;
    let messages: Vec<(&str, &str)> = report
        .tests
        .iter()
        .map(|t| (t.name.as_str(), t.message.as_str()))
        .collect();
    assert_eq!(messages.len(), 2, "{:?}", report.diagnostics);
    assert!(
        messages[0]
            .1
            .contains("expect(\"prompt\"): the result is a value nested deeper than 64 levels"),
        "{messages:?}"
    );
    // The flow's own call with the deep argument failed at its line, as test_flow asserts.
    assert!(report.tests[1].passed, "{messages:?}");
    assert!(
        !report
            .diagnostics
            .iter()
            .any(|d| d.code.starts_with("evaluation-")),
        "{:?}",
        report.diagnostics
    );
}

#[tokio::test]
async fn deep_step_inputs_fail_the_step_before_any_child() {
    // An unrunnable child: any spawn would be Unavailable, so a failed step proves none ran.
    let slots = Semaphore::new(1);
    let missing = Runner {
        slots: &slots,
        deadline: Duration::from_secs(60),
        program: PathBuf::from("/nonexistent/slopd"),
    };
    let sources = Sources::from([("f.star".to_owned(), FLOW.to_owned())]);
    let deep = deep_json(130);
    let call = Call {
        name: "notify.host".to_owned(),
        args: json!({"text": "x"}),
    };
    let journal = [JournalEntry {
        idx: 0,
        call,
        state: JournalState::Finished,
        outcome: Some(Outcome::Value(deep.clone())),
        place: None,
        started_ms: 1,
        finished_ms: Some(2),
    }];
    for (inputs, event, journal, what) in [
        (json!({"x": deep.clone()}), None, &[][..], "a run input"),
        (json!({}), Some(&deep), &[][..], "the trigger event"),
        (
            json!({}),
            None,
            &journal[..],
            "journal entry 0 (notify.host)",
        ),
    ] {
        let evaluation = step_with(&missing, &sources, "f.star", &inputs, event, journal)
            .await
            .expect("failed, not unavailable");
        assert_eq!(
            evaluation.step,
            Step::Failed {
                message: format!("{what} is a value nested deeper than 64 levels"),
                line: None
            }
        );
    }
}

#[tokio::test]
async fn an_undecodable_reply_is_a_limit_not_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("child");
    crate::test_support::write_executable(
        &program,
        &format!("#!/bin/sh\ncat >/dev/null\necho '{REPLY_MARKER}{{\"kind\": [[['\n"),
        0o755,
    );
    let slots = Semaphore::new(1);
    let garbled = Runner {
        slots: &slots,
        deadline: Duration::from_secs(60),
        program,
    };
    let sources = Sources::from([("f.star".to_owned(), FLOW.to_owned())]);
    let evaluation = step_with(&garbled, &sources, "f.star", &json!({}), None, &[])
        .await
        .expect("a limit fails the step; it is not retried");
    let Step::Failed { message, .. } = &evaluation.step else {
        panic!("{:?}", evaluation.step)
    };
    assert!(
        message.starts_with(&format!("{LIMIT_MESSAGE}: its result could not be read")),
        "{message}"
    );
}

/// A fake child: a shell script with `body`, run in place of `slopd flows-eval`.
fn fake_child(dir: &std::path::Path, name: &str, body: &str) -> PathBuf {
    let program = dir.join(name);
    crate::test_support::write_executable(&program, &format!("#!/bin/sh\n{body}\n"), 0o755);
    program
}

#[tokio::test]
async fn a_step_request_past_the_cap_fails_the_run_before_any_child() {
    let slots = Semaphore::new(1);
    let missing = Runner {
        slots: &slots,
        deadline: Duration::from_secs(60),
        program: PathBuf::from("/nonexistent/slopd"),
    };
    let sources = Sources::from([("f.star".to_owned(), FLOW.to_owned())]);
    // 40 calls with results just under the per-value cap: over 32 MiB in all.
    let result = "x".repeat(MAX_VALUE_BYTES - 100);
    let journal: Vec<JournalEntry> = (0..40)
        .map(|idx| JournalEntry {
            idx,
            call: Call {
                name: "prompt".to_owned(),
                args: json!({"name": "p", "vars": {}}),
            },
            state: JournalState::Finished,
            outcome: Some(Outcome::Value(json!(result))),
            place: None,
            started_ms: 1,
            finished_ms: Some(2),
        })
        .collect();
    let evaluation = step_with(&missing, &sources, "f.star", &json!({}), None, &journal)
        .await
        .expect("a limit fails the step; it is not retried");
    let Step::Failed { message, .. } = &evaluation.step else {
        panic!("{:?}", evaluation.step)
    };
    assert_eq!(
        message,
        &format!("{LIMIT_MESSAGE}: its input (sources, inputs and journal) is larger than 32 MiB")
    );
}

#[tokio::test]
async fn a_child_that_stops_reading_is_a_limit_only_when_killed() {
    let dir = tempfile::tempdir().unwrap();
    // A request larger than a pipe's buffer, so the write meets the closed end.
    let sources = Sources::from([
        ("f.star".to_owned(), FLOW.to_owned()),
        ("big.star".to_owned(), "x".repeat(2 << 20)),
    ]);
    let slots = Semaphore::new(1);
    let run = |program| Runner {
        slots: &slots,
        deadline: Duration::from_secs(60),
        program,
    };
    let left = run(fake_child(dir.path(), "exits", "exit 3"));
    let step = step_with(&left, &sources, "f.star", &json!({}), None, &[]).await;
    let EvalUnavailable(message) = step.unwrap_err();
    assert!(
        message.contains("closed its input early (exit status: 3)"),
        "{message}"
    );

    let killed = run(fake_child(dir.path(), "aborts", "kill -ABRT $$"));
    let evaluation = step_with(&killed, &sources, "f.star", &json!({}), None, &[])
        .await
        .expect("killed by a signal: a limit");
    let Step::Failed { message, .. } = &evaluation.step else {
        panic!("{:?}", evaluation.step)
    };
    assert!(message.starts_with(LIMIT_MESSAGE), "{message}");
    assert!(message.contains("SIGABRT"), "{message}");
}

#[tokio::test]
async fn a_child_that_fails_its_setup_is_unavailable_whatever_the_request_size() {
    let dir = tempfile::tempdir().unwrap();
    let slots = Semaphore::new(1);
    let small = Sources::from([("f.star".to_owned(), FLOW.to_owned())]);
    let large = Sources::from([
        ("f.star".to_owned(), FLOW.to_owned()),
        ("big.star".to_owned(), "x".repeat(2 << 20)),
    ]);
    // As serve() does when setrlimit is refused: before reading the request.
    let refused = fake_child(
        dir.path(),
        "setup",
        &format!("echo 'flows-eval setup: Operation not permitted' >&2\nexit {SETUP_FAILED}"),
    );
    for sources in [&small, &large] {
        let runner = Runner {
            slots: &slots,
            deadline: Duration::from_secs(60),
            program: refused.clone(),
        };
        let step = step_with(&runner, sources, "f.star", &json!({}), None, &[]).await;
        assert_eq!(
            step.unwrap_err(),
            EvalUnavailable(
                "the evaluation process could not start: flows-eval setup: Operation not permitted"
                    .to_owned()
            )
        );
    }
    // Any other exit without a reply on a small request is still the flow's limit.
    let other = Runner {
        slots: &slots,
        deadline: Duration::from_secs(60),
        program: fake_child(dir.path(), "other", "cat >/dev/null\nexit 1"),
    };
    let evaluation = step_with(&other, &small, "f.star", &json!({}), None, &[])
        .await
        .unwrap();
    assert!(
        matches!(evaluation.step, Step::Failed { .. }),
        "{:?}",
        evaluation.step
    );
}

#[tokio::test]
async fn loads_are_read_in_children_and_a_file_past_the_limit_hides_no_other() {
    let deep = format!("X = {}1{}\n", "(".repeat(200_000), ")".repeat(200_000));
    let files = Sources::from([
        (
            "top.star".to_owned(),
            "load(\"lib.star\", \"f\")\n".to_owned(),
        ),
        ("lib.star".to_owned(), "def f():\n    pass\n".to_owned()),
        ("broken.star".to_owned(), "def (:\n".to_owned()),
        ("deep.star".to_owned(), deep),
    ]);
    let read = loads_isolated(&files).await.expect("read");
    let loads = &read.loads;
    assert_eq!(
        loads.get("top.star"),
        Some(&Some(["lib.star".to_owned()].into()))
    );
    assert_eq!(loads.get("lib.star"), Some(&Some(Default::default())));
    assert_eq!(loads.get("broken.star"), Some(&None));
    // Whether the parser survives it or the child stops: never the daemon's stack.
    assert!(loads.contains_key("deep.star"));

    // No child to run: try again, never a guess.
    let slots = Semaphore::new(1);
    let missing = Runner {
        slots: &slots,
        deadline: Duration::from_secs(60),
        program: PathBuf::from("/nonexistent/slopd"),
    };
    loads_with(&missing, &files)
        .await
        .expect_err("no child to run");
}

/// A loaded host can run a child past its deadline on a file that is fine.
#[tokio::test]
async fn a_file_whose_child_ran_out_of_time_is_told_from_one_that_does_not_parse() {
    let dir = tempfile::tempdir().unwrap();
    let slots = Semaphore::new(1);
    let stuck = Runner {
        slots: &slots,
        deadline: Duration::from_millis(200),
        program: fake_child(dir.path(), "stuck", "cat >/dev/null\nexec sleep 60"),
    };
    let files = Sources::from([
        ("a.star".to_owned(), "X = 1\n".to_owned()),
        ("b.star".to_owned(), "Y = 1\n".to_owned()),
    ]);
    let read = loads_with(&stuck, &files).await.expect("a verdict");
    assert_eq!(read.loads["a.star"], None, "counted as not parsing");
    assert!(read.timed_out.contains("a.star") && read.timed_out.contains("b.star"));

    let others = Sources::new();
    let request = CheckRequest {
        path: "a.star",
        text: "X = 1\n",
        test_text: None,
        run_tests: false,
        others: &others,
    };
    let parts = parts_with(&stuck, &request).await;
    assert!(parts.settled && parts.timed_out);

    // A child that crashed gives the same answer every time.
    let crashing = Runner {
        slots: &slots,
        deadline: Duration::from_secs(60),
        program: fake_child(dir.path(), "crashing", "cat >/dev/null\nexit 1"),
    };
    let read = loads_with(&crashing, &files).await.expect("a verdict");
    assert_eq!(read.loads["a.star"], None);
    assert!(read.timed_out.is_empty());
    let parts = parts_with(&crashing, &request).await;
    assert!(parts.settled && !parts.timed_out);
}

#[test]
fn a_timed_out_result_is_kept_for_a_while_and_each_time_longer() {
    let start = Instant::now();
    let after = |secs| start + Duration::from_secs(secs);
    let settled = Kept::next(None, "read", false, start);
    assert_eq!(settled.get(after(1_000_000)), Some(&"read"));

    let mut kept = Kept::next(None, "late", true, start);
    let mut at = 0;
    for wait in [30, 60, 120, 240, 480, 960, 1_920, 3_600, 3_600] {
        assert_eq!(kept.get(after(at + wait - 1)), Some(&"late"));
        at += wait;
        assert_eq!(kept.get(after(at)), None);
        kept = Kept::next(Some(kept), "late", true, after(at));
    }
    // Read at last.
    let read = Kept::next(Some(kept), "read", false, after(at));
    assert_eq!(read.get(after(1_000_000)), Some(&"read"));
}

#[test]
fn a_timeout_among_overlapping_reads_neither_replaces_a_result_nor_counts_twice() {
    let start = Instant::now();
    let after = |secs| start + Duration::from_secs(secs);
    let settled = Kept::next(None, "read", false, start);
    let settled = Kept::next(Some(settled), "late", true, after(5));
    assert_eq!(settled.get(after(1_000_000)), Some(&"read"));

    let first = Kept::next(None, "late", true, start);
    let second = Kept::next(Some(first), "late", true, after(5));
    assert_eq!(second.get(after(29)), Some(&"late"));
    assert_eq!(second.get(after(30)), None);
}
