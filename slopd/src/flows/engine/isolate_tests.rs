use serde_json::json;

use super::*;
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
    assert_eq!(
        report.summary.hash,
        super::super::evaluate::sha256_hex(&text)
    );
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
    let started = std::time::Instant::now();
    let message = run_child(&asked, Duration::from_secs(1)).await.unwrap_err();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(message, format!("{LIMIT_MESSAGE}: no result within 1 s"));
}

#[tokio::test]
async fn a_step_runs_in_a_child_and_an_over_limit_step_fails() {
    let sources = Sources::from([("deliver.star".to_owned(), DELIVER.clone())]);
    let evaluation =
        evaluate_isolated(&sources, "deliver.star", &deliver_inputs(), None, &[]).await;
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
        line: evaluation.line,
        started_ms: 1,
        finished_ms: Some(2),
    }];
    let next = evaluate_isolated(&sources, "deliver.star", &deliver_inputs(), None, &journal).await;
    assert_eq!(next.calls, 2, "{:?}", next.step);

    let big = Sources::from([(
        "f.star".to_owned(),
        "def main():\n    return len([0] * 2000000000)\n\nflow(name=\"m\", on=start(), main=main)\n"
            .to_owned(),
    )]);
    let evaluation = evaluate_isolated(&big, "f.star", &json!({}), None, &[]).await;
    let Step::Failed { message, line } = &evaluation.step else {
        panic!("{:?}", evaluation.step)
    };
    assert!(message.starts_with(LIMIT_MESSAGE), "{message}");
    assert_eq!(*line, None);
}
