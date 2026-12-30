use super::*;
use crate::shared::wire::{FlowTestResult, FlowTrigger};

fn summary() -> FlowSummary {
    FlowSummary {
        project: "p-1".into(),
        project_name: "hunt".into(),
        name: "deliver".into(),
        title: "Deliver".into(),
        mode: "on".into(),
        approval: "not_required".into(),
        valid: true,
        hash: "0123456789abcdef".into(),
        review_hash: "fedcba9876543210".into(),
        tests_hash: String::new(),
        description: "Rebase, check, review and land a worktree.\nSecond line.".into(),
        key: Some("worktree".into()),
        live_runs: 2,
        needs_you: 1,
        triggers: vec![FlowTrigger {
            r#type: "start".into(),
            summary: "start()".into(),
        }],
        inputs: vec![FlowInput {
            name: "worktree".into(),
            kind: "worktree".into(),
            description: "The work to deliver".into(),
            ..FlowInput::default()
        }],
    }
}

fn diagnostic(severity: &str, line: u32, column: u32, code: &str) -> FlowDiagnostic {
    FlowDiagnostic {
        severity: severity.into(),
        stage: "types".into(),
        message: "bad".into(),
        line,
        column,
        code: code.into(),
        ..FlowDiagnostic::default()
    }
}

#[test]
fn the_list_shows_mode_approval_validity_and_live_runs() {
    let mut pending = summary();
    pending.name = "triage".into();
    pending.title = String::new();
    pending.mode = "off".into();
    pending.approval = "pending".into();
    pending.valid = false;
    pending.live_runs = 0;
    pending.description = String::new();
    // A project the daemon has no name for keeps its ID.
    pending.project_name = String::new();
    assert_eq!(
        flow_list(&[summary(), pending]),
        "hunt/deliver (Deliver)  on       2 live, 1 need you\n\
         \x20 Rebase, check, review and land a worktree.\n\
         p-1/triage  off      approval pending  invalid"
    );
    assert_eq!(flow_list(&[]), "No flows.");
}

#[test]
fn a_flow_shows_its_summary_triggers_inputs_and_diagnostics() {
    let text = flow_source(&FlowSource {
        summary: Some(summary()),
        diagnostics: vec![FlowDiagnostic {
            path: "deliver.star".into(),
            ..diagnostic("warning", 4, 2, "unused-variable")
        }],
        ..FlowSource::default()
    });
    assert!(
        text.starts_with("deliver (Deliver)\n  Rebase, check"),
        "{text}"
    );
    assert!(
        text.contains("source    valid\nhash      0123456789abcdef\nreview    fedcba9876543210\n"),
        "{text}"
    );
    assert!(text.contains("key       worktree (one live run per value)\n"));
    assert!(text.contains("triggers\n  start()\n"), "{text}");
    assert!(
        text.contains("inputs\n  --worktree  worktree, required: The work to deliver\n"),
        "{text}"
    );
    assert!(
        text.ends_with("diagnostics\n  deliver.star:4:2: warning: bad [types/unused-variable]"),
        "{text}"
    );
}

#[test]
fn check_replies_list_diagnostics_and_tests_and_count_failures() {
    let reply = FlowCheckReply {
        diagnostics: vec![
            diagnostic("error", 12, 5, ""),
            diagnostic("warning", 0, 0, "wait-without-timeout"),
            // The test list carries this one: it is neither printed nor counted twice.
            diagnostic("error", 30, 0, "test-failed"),
        ],
        tests: vec![
            FlowTestResult {
                name: "test_lands".into(),
                passed: true,
                ..FlowTestResult::default()
            },
            FlowTestResult {
                name: "test_retries".into(),
                passed: false,
                message: "diverged at task.send".into(),
                line: 30,
                ..FlowTestResult::default()
            },
        ],
        ..FlowCheckReply::default()
    };
    assert_eq!(
        check_reply(&reply, "deliver.star"),
        "  deliver.star:12:5: error: bad [types]\n\
         \x20 deliver.star: warning: bad [types/wait-without-timeout]\n\
         \x20 ok      test_lands\n\
         \x20 FAILED  test_retries (line 30): diverged at task.send\n\
         1 errors, 1 warnings; 1 of 2 tests passed"
    );
    assert_eq!(check_failures(&reply), (1, 1));
    assert_eq!(check_failures(&FlowCheckReply::default()), (0, 0));
}

fn run_summary_value() -> RunSummary {
    RunSummary {
        id: "r9".into(),
        project: "p-1".into(),
        project_name: "hunt".into(),
        flow: "deliver".into(),
        status: "needs_you".into(),
        mode: "on".into(),
        subject: Some(FlowLink {
            kind: "worktree".into(),
            id: "wt-a".into(),
            label: "feature x".into(),
        }),
        waiting_on: "your decision".into(),
        decision: Some("d-3".into()),
        started_ms: 1,
        updated_ms: 1,
        ..RunSummary::default()
    }
}

#[test]
fn a_run_shows_its_wait_timeline_log_and_created_objects() {
    let text = run_detail(&RunDetail {
        run: Some(run_summary_value()),
        calls: vec![
            FlowCallView {
                idx: 0,
                name: "worktree.rebase".into(),
                args_json: r#"{"onto":"main"}"#.into(),
                state: "finished".into(),
                outcome_json: r#"{"ok":true}"#.into(),
                line: 12,
                ..FlowCallView::default()
            },
            FlowCallView {
                idx: 1,
                name: "host.run".into(),
                args_json: "{}".into(),
                state: "finished".into(),
                outcome_json: "not allowed".into(),
                error: true,
                links: vec![FlowLink {
                    kind: "task".into(),
                    id: "t1".into(),
                    label: String::new(),
                }],
                ..FlowCallView::default()
            },
        ],
        log: vec!["rebased".into()],
        inputs_json: r#"{"worktree":"wt-a"}"#.into(),
        source_hash: "abc".into(),
        created: vec![FlowLink {
            kind: "agent".into(),
            id: "reviewer-1".into(),
            label: "reviewer-1".into(),
        }],
    });
    assert!(
        text.starts_with(
            "run r9  hunt/deliver  [needs_you]\nsubject   worktree wt-a (feature x)\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("waiting   your decision (decision d-3)\n"),
        "{text}"
    );
    assert!(
        text.contains("answer    slopctl decision show d-3"),
        "{text}"
    );
    assert!(
        text.contains(
            "timeline\n#0 worktree.rebase  finished  line 12\n    args   {\"onto\":\"main\"}\n    ->     {\"ok\":true}\n\
             #1 host.run  finished\n    error  not allowed\n    task t1\n"
        ),
        "{text}"
    );
    assert!(
        text.ends_with("log\n  rebased\ncreated (outlives a cancel)\n  agent reviewer-1"),
        "{text}"
    );
}

#[test]
fn uncertain_runs_name_retry_and_skip_and_long_values_are_cut() {
    let mut run = run_summary_value();
    run.status = "uncertain".into();
    run.waiting_on = String::new();
    run.decision = None;
    let text = run_summary(&run);
    assert!(text.contains("slopctl flow run retry r9"), "{text}");
    assert!(text.contains("slopctl flow run skip r9"), "{text}");
    assert!(!text.contains("waiting"), "{text}");
    let long = "x".repeat(VALUE_LIMIT + 10);
    assert_eq!(cut(&long).chars().count(), VALUE_LIMIT + 1);
    assert_eq!(cut("a\nb"), "a b");
}

#[test]
fn run_lists_and_dry_runs_read_in_one_line_per_item() {
    let text = run_list(&[run_summary_value()]);
    assert!(
        text.starts_with(
            "r9  deliver  [needs_you]  worktree wt-a (feature x)  waiting on your decision (decision d-3)  "
        ),
        "{text}"
    );
    assert_eq!(run_list(&[]), "No runs.");
    let text = dry_run(&FlowDryRunReply {
        calls: vec![FlowCallView {
            idx: 0,
            name: "card.update".into(),
            state: "planned".into(),
            ..FlowCallView::default()
        }],
        outcome: "waiting".into(),
        error: String::new(),
        log: Vec::new(),
    });
    assert_eq!(
        text,
        "#0 card.update  planned\noutcome  waiting (stopped at the first wait)"
    );
}

#[test]
fn hostile_flow_and_run_text_cannot_rewrite_the_terminal_or_add_lines() {
    let mut flow = summary();
    flow.title = "Deliver\n  --worktree  fake input".into();
    flow.description = "ok\u{1b}[2J\u{1b}[Hcleared\r".into();
    let text = flow_source(&FlowSource {
        summary: Some(flow.clone()),
        ..FlowSource::default()
    });
    assert!(!text.contains('\u{1b}') && !text.contains('\r'), "{text}");
    assert!(
        text.starts_with("deliver (Deliver\\n  --worktree  fake input)\n"),
        "{text}"
    );
    assert!(flow_list(&[flow]).contains("ok\\u{1b}[2J"));

    let mut run = run_summary_value();
    run.error = "boom\u{9b}31m".into();
    run.waiting_on = "task\nanswer    slopctl decision answer d-9 land".into();
    let text = run_detail(&RunDetail {
        run: Some(run),
        log: vec!["line\u{1b}]0;title\u{7}".into()],
        calls: vec![FlowCallView {
            name: "host.run".into(),
            outcome_json: "denied\r\u{1b}[1Aok".into(),
            error: true,
            ..FlowCallView::default()
        }],
        ..RunDetail::default()
    });
    assert!(!text.chars().any(|c| c.is_control() && c != '\n'), "{text}");
    // The spoofed answer line stays inside the wait line.
    assert!(
        !text.contains("\nanswer    slopctl decision answer d-9"),
        "{text}"
    );
    assert!(text.ends_with("log\n  line\\u{1b}]0;title\\u{7}"), "{text}");
}

#[test]
fn a_deadline_shows_even_when_the_wait_has_no_label() {
    let mut run = run_summary_value();
    run.status = "waiting".into();
    run.waiting_on = String::new();
    run.decision = None;
    run.deadline_ms = Some(u64::MAX / 2);
    let shown = run_summary(&run);
    assert!(shown.contains("\nuntil     deadline in "), "{shown}");
    assert!(!shown.contains("waiting   "), "{shown}");
    let listed = run_list(&[run]);
    assert!(listed.contains("  deadline in "), "{listed}");
    assert!(!listed.contains("waiting on"), "{listed}");
}
