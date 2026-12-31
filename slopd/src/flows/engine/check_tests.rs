use std::cell::RefCell;

use super::*;
use crate::flows::engine::fixtures::{DELIVER, DELIVER_TEST};

fn run(path: &str, text: &str, others: &Sources) -> CheckReport {
    check(
        &CheckRequest {
            path,
            text,
            test_text: None,
            run_tests: false,
            others,
        },
        &NoWorkspaceChecks,
    )
}

fn codes(report: &CheckReport) -> Vec<(&'static str, &'static str, String, u32)> {
    report
        .diagnostics
        .iter()
        .map(|d| {
            (
                d.stage.as_str(),
                d.severity.as_str(),
                d.code.clone(),
                d.range.line,
            )
        })
        .collect()
}

fn errors(report: &CheckReport) -> Vec<&Diagnostic> {
    report
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .collect()
}

/// Deliver with the host command it runs declared.
fn deliver_with_limits() -> String {
    DELIVER.replace(
        "    main=deliver,\n)",
        "    main=deliver,\n    limits=limits(host_commands=[\"vm-live\"]),\n)",
    )
}

#[test]
fn deliver_needs_its_host_command_declared() {
    let report = run("deliver.star", &DELIVER, &Sources::new());
    let host: Vec<u32> = errors(&report)
        .iter()
        .map(|d| {
            assert_eq!(
                (d.stage, d.code.as_str()),
                (Stage::Workspace, "host-command"),
                "{d:?}"
            );
            d.range.line
        })
        .collect();
    assert_eq!(host.len(), 3, "{:?}", report.diagnostics);
    assert!(!report.summary.valid);

    let report = run("deliver.star", &deliver_with_limits(), &Sources::new());
    assert!(errors(&report).is_empty(), "{:?}", report.diagnostics);
    assert!(report.summary.valid);
    // checks.run(wt) waits for the verdict without a timeout.
    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.code == "wait-without-timeout" && d.message.starts_with("checks.run")),
        "{:?}",
        report.diagnostics
    );
}

#[test]
fn the_summary_reads_the_declaration() {
    let report = run("deliver.star", &deliver_with_limits(), &Sources::new());
    let summary = &report.summary;
    assert_eq!(summary.title, "Deliver");
    assert_eq!(
        summary.triggers,
        vec![TriggerSummary {
            kind: "start".to_owned(),
            summary: "start()".to_owned()
        }]
    );
    let inputs: Vec<&str> = summary
        .inputs
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(inputs, vec!["worktree", "agent"]);
    assert_eq!(summary.key.as_deref(), Some("worktree"));
    assert_eq!(summary.hash, sha256_hex(deliver_with_limits()));
}

#[test]
fn deliver_tests_run_in_the_test_stage() {
    let text = deliver_with_limits();
    let report = check(
        &CheckRequest {
            path: "deliver.star",
            text: &text,
            test_text: Some(DELIVER_TEST),
            run_tests: true,
            others: &Sources::new(),
        },
        &NoWorkspaceChecks,
    );
    assert_eq!(report.tests.len(), 5);
    assert!(report.tests.iter().all(|t| t.passed), "{:?}", report.tests);
    assert!(report.summary.valid, "{:?}", report.diagnostics);

    let failing = DELIVER_TEST.replace(
        "assert_eq(r.error, \"gave up after 6 rounds\")",
        "assert_eq(r.error, \"gave up\")",
    );
    let report = check(
        &CheckRequest {
            path: "deliver.star",
            text: &text,
            test_text: Some(&failing),
            run_tests: true,
            others: &Sources::new(),
        },
        &NoWorkspaceChecks,
    );
    let failed = errors(&report);
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!(failed[0].stage, Stage::Test);
    assert_eq!(failed[0].path, "deliver_test.star");
    let line = u32::try_from(
        failing
            .lines()
            .position(|line| line.contains("\"gave up\""))
            .unwrap(),
    )
    .unwrap()
        + 1;
    assert_eq!(failed[0].range.line, line);
    assert!(
        failed[0]
            .message
            .starts_with("test_gives_up_after_6_rounds: "),
        "{}",
        failed[0].message
    );
    assert!(!report.summary.valid);
}

#[test]
fn a_syntax_error_stops_the_pipeline() {
    let report = run("f.star", "def main(:\n    pass\n", &Sources::new());
    assert_eq!(
        codes(&report),
        vec![("syntax", "error", "syntax".to_owned(), 1)]
    );
    let range = report.diagnostics[0].range;
    assert!(range.column >= 1 && range.end_line >= 1, "{range:?}");
    assert!(!report.summary.valid);
    assert_eq!(report.summary.title, "");
}

#[test]
fn lint_and_types_report_with_positions() {
    let text = "def main(wt: Worktree):\n    unused = 1\n    return wt.nmae\n\nflow(name=\"m\", on=start(), inputs={\"wt\": param.worktree()}, key=\"wt\", main=main)\n";
    let report = run("f.star", text, &Sources::new());
    let found = codes(&report);
    assert!(
        found.contains(&("lint", "warning", "unused-assign".to_owned(), 2)),
        "{found:?}"
    );
    let typo = errors(&report);
    assert_eq!(typo.len(), 1, "{found:?}");
    assert_eq!((typo[0].stage, typo[0].range.line), (Stage::Types, 3));
    assert!(typo[0].range.column > 1);
    assert_eq!(typo[0].path, "f.star");
}

#[test]
fn loaded_files_are_typechecked_and_their_paths_checked() {
    let lib = "def label(wt: Worktree) -> str:\n    return wt.name\n";
    let others = Sources::from([("lib.star".to_owned(), lib.to_owned())]);
    let uses = |call: &str| {
        format!(
            "load(\"lib.star\", \"label\")\ndef main(wt: Worktree):\n    return {call}\n\nflow(name=\"m\", on=start(), inputs={{\"wt\": param.worktree()}}, key=\"wt\", main=main)\n"
        )
    };
    let report = run("f.star", &uses("label(wt)"), &others);
    assert!(errors(&report).is_empty(), "{:?}", report.diagnostics);
    let report = run("f.star", &uses("label(1)"), &others);
    assert_eq!(errors(&report).len(), 1, "{:?}", report.diagnostics);
    assert_eq!(errors(&report)[0].stage, Stage::Types);

    let broken_lib = Sources::from([(
        "lib.star".to_owned(),
        "def label(wt: Worktree) -> str:\n    return wt.nmae\n".to_owned(),
    )]);
    let report = run("f.star", &uses("label(wt)"), &broken_lib);
    assert!(
        errors(&report)
            .iter()
            .any(|d| d.path == "lib.star" && d.range.line == 2),
        "{:?}",
        report.diagnostics
    );

    for path in ["../x.star", "missing.star"] {
        let text = format!(
            "load(\"{path}\", \"x\")\ndef main():\n    return x\n\nflow(name=\"m\", on=start(), main=main)\n"
        );
        let report = run("f.star", &text, &Sources::new());
        assert!(
            errors(&report)
                .iter()
                .any(|d| d.code == "load" && d.range.line == 1),
            "{path}: {:?}",
            report.diagnostics
        );
    }
}

fn with_main(body: &str, decl: &str) -> String {
    format!(
        "def main(wt: Worktree, agent: Agent):\n{body}\n\nflow(name=\"m\", on=start(), inputs={{\"wt\": param.worktree(), \"agent\": param.agent()}}, {decl}main=main)\n"
    )
}

#[test]
fn static_workspace_rules() {
    let cases = [
        // (body, declaration extras, expected code, severity)
        (
            "    ask.host(text=\"why?\")",
            "key=\"wt\", ",
            "ask-without-answer",
            Severity::Error,
        ),
        (
            "    ask.host(text=\"go?\", choices={\"go\": \"Go\"}, comment=\"optional\")",
            "key=\"wt\", ",
            "ask-comment",
            Severity::Error,
        ),
        (
            "    task.send(to=agent, text=\"x\", wait=True)",
            "key=\"wt\", ",
            "wait-without-timeout",
            Severity::Warning,
        ),
        (
            "    worker.spawn(template=\"t\", task=\"x\").result()",
            "key=\"wt\", ",
            "wait-without-timeout",
            Severity::Warning,
        ),
        (
            "    task.send(to=agent, text=\"x\", wait=True, timeout=\"8 hours\")",
            "key=\"wt\", ",
            "duration",
            Severity::Error,
        ),
        (
            "    worker.spawn(template=\"t\", task=\"x\").wait(timeout=\"1h\", on_timeout=\"fail\")",
            "key=\"wt\", ",
            "on-timeout",
            Severity::Error,
        ),
        (
            "    sleep(\"soon\")",
            "key=\"wt\", ",
            "duration",
            Severity::Error,
        ),
        (
            "    host.run(\"rm\", [\"-rf\"])",
            "key=\"wt\", limits=limits(host_commands=[\"vm-live\"]), ",
            "host-command",
            Severity::Error,
        ),
        ("    return 1", "", "start-without-key", Severity::Warning),
        (
            "    return 1",
            "key=\"nope\", ",
            "unknown-key",
            Severity::Error,
        ),
    ];
    for (body, decl, code, severity) in cases {
        let report = run("f.star", &with_main(body, decl), &Sources::new());
        let hits: Vec<&Diagnostic> = report
            .diagnostics
            .iter()
            .filter(|d| d.code == code)
            .collect();
        assert_eq!(hits.len(), 1, "{body} / {decl}: {:?}", report.diagnostics);
        assert_eq!(hits[0].severity, severity, "{code}");
        assert_eq!(hits[0].stage, Stage::Workspace, "{code}");
        assert!(hits[0].range.line > 0, "{code}");
    }

    let fine = [
        "    ask.host(text=\"why?\", comment=\"required\")",
        "    ask.host(text=\"ok?\", choices={\"yes\": \"Yes\", \"no\": choice(\"No\", comment=\"required\")})",
        "    task.send(to=agent, text=\"x\", wait=True, timeout=\"8h\")",
        "    task.send(to=agent, text=\"x\")",
        "    worker.spawn(template=\"t\", task=\"x\").result(timeout=\"1h 30min\")",
        "    sleep(\"10min\")",
    ];
    for body in fine {
        let report = run("f.star", &with_main(body, "key=\"wt\", "), &Sources::new());
        let workspace: Vec<&Diagnostic> = report
            .diagnostics
            .iter()
            .filter(|d| d.stage == Stage::Workspace)
            .collect();
        assert!(workspace.is_empty(), "{body}: {workspace:?}");
    }
}

#[test]
fn declaration_problems_are_errors() {
    let none = run("f.star", "def main():\n    return 1\n", &Sources::new());
    assert!(
        errors(&none).iter().any(|d| d.code == "declaration"),
        "{:?}",
        none.diagnostics
    );

    let top = run(
        "f.star",
        "CARD = card.get(\"SW-1\")\ndef main():\n    return 1\nflow(name=\"m\", on=start(), main=main)\n",
        &Sources::new(),
    );
    let found = codes(&top);
    assert!(
        found.contains(&("workspace", "error", "top-level-call".to_owned(), 1)),
        "{found:?}"
    );

    let mismatch = run(
        "f.star",
        "def main(worktree):\n    return 1\nflow(name=\"m\", on=card.moved(to=\"review\"), inputs={\"wt\": param.worktree()}, main=main)\n",
        &Sources::new(),
    );
    let found = errors(&mismatch);
    assert!(
        found.iter().any(|d| d.code == "main-parameters"
            && d.message.contains("inputs by name: wt (and `event`")),
        "{found:?}"
    );
    assert_eq!(
        mismatch.summary.triggers[0].summary,
        "card.moved(to=\"review\")"
    );
}

#[test]
fn trigger_summaries_read_like_source() {
    let schedule = TriggerSpec::Schedule {
        at: Some("Mon..Fri 09:00".to_owned()),
        every: None,
        timezone: Some("UTC".to_owned()),
    };
    assert_eq!(
        trigger_summary(&schedule).summary,
        "schedule(at=\"Mon..Fri 09:00\", timezone=\"UTC\")"
    );
    let event = TriggerSpec::Event {
        kind: "check.finished".to_owned(),
        filter: BTreeMap::from([("passed".to_owned(), Json::Bool(false))]),
    };
    assert_eq!(
        trigger_summary(&event),
        TriggerSummary {
            kind: "event".to_owned(),
            summary: "check.finished(passed=False)".to_owned()
        }
    );
}

/// Records what the live checks were given and reports one problem.
struct Live(RefCell<Vec<CallSite>>);

impl WorkspaceChecks for Live {
    fn check(&self, flow: &FlowFacts) -> Vec<Diagnostic> {
        self.0.borrow_mut().extend(flow.calls.iter().cloned());
        let site = flow
            .calls
            .iter()
            .find(|site| site.callee == "worker.spawn")
            .unwrap();
        vec![Diagnostic::new(
            Severity::Error,
            Stage::Workspace,
            "unknown-template",
            &flow.path,
            site.range,
            "no template claude-reviewer".to_owned(),
        )]
    }
}

#[test]
fn live_checks_see_call_sites_with_literal_arguments() {
    let live = Live(RefCell::new(Vec::new()));
    let text = deliver_with_limits();
    let report = check(
        &CheckRequest {
            path: "deliver.star",
            text: &text,
            test_text: None,
            run_tests: false,
            others: &Sources::new(),
        },
        &live,
    );
    assert!(!report.summary.valid);
    let calls = live.0.borrow();
    let spawn = calls
        .iter()
        .find(|site| site.callee == "worker.spawn")
        .unwrap();
    assert_eq!(
        spawn.keyword("template"),
        Some(&Some(Json::String("claude-reviewer".to_owned())))
    );
    assert_eq!(spawn.keyword("worktree"), Some(&None), "not a literal");
    let result = calls
        .iter()
        .find(|site| site.callee == "worker.spawn().result")
        .unwrap();
    assert_eq!(result.range.line, spawn.range.line);
    assert!(result.range.end_column > spawn.range.end_column);
    let prompt = calls.iter().find(|site| site.callee == "prompt").unwrap();
    assert_eq!(
        prompt.positional,
        vec![Some(Json::String("review-worktree".to_owned()))]
    );
}

#[test]
fn test_paths_follow_the_flow() {
    assert_eq!(test_path("deliver.star"), "deliver_test.star");
}

/// Records the call sites the live checks were given.
struct Sites(RefCell<Vec<CallSite>>);

impl WorkspaceChecks for Sites {
    fn check(&self, flow: &FlowFacts) -> Vec<Diagnostic> {
        self.0.borrow_mut().extend(flow.calls.iter().cloned());
        Vec::new()
    }
}

#[test]
fn calls_in_loaded_files_are_checked_against_the_flows_declaration() {
    // f.star loads lib.star, which loads deploy.star; only deploy.star runs host.run.
    let others = Sources::from([
        (
            "lib.star".to_owned(),
            "load(\"deploy.star\", \"deploy\")\nship = deploy\n".to_owned(),
        ),
        (
            "deploy.star".to_owned(),
            "def deploy(name):\n    return host.run(\"vm-live\", [name])\n".to_owned(),
        ),
    ]);
    let flow = |decl: &str| {
        format!(
            "load(\"lib.star\", \"ship\")\nload(\"deploy.star\", \"deploy\")\ndef main(wt: Worktree):\n    ship(wt.name)\n    return deploy(wt.name)\n\nflow(name=\"m\", on=start(), inputs={{\"wt\": param.worktree()}}, key=\"wt\", {decl}main=main)\n"
        )
    };
    let sites = Sites(RefCell::new(Vec::new()));
    let text = flow("");
    let report = check(
        &CheckRequest {
            path: "f.star",
            text: &text,
            test_text: None,
            run_tests: false,
            others: &others,
        },
        &sites,
    );
    let host: Vec<(&str, u32)> = errors(&report)
        .iter()
        .filter(|d| d.code == "host-command")
        .map(|d| (d.path.as_str(), d.range.line))
        .collect();
    // Loaded twice, collected once.
    assert_eq!(host, vec![("deploy.star", 2)], "{:?}", report.diagnostics);
    assert!(!report.summary.valid);
    let live: Vec<(String, String)> = sites
        .0
        .borrow()
        .iter()
        .filter(|site| site.callee == "host.run")
        .map(|site| (site.callee.clone(), site.path.clone()))
        .collect();
    assert_eq!(
        live,
        vec![("host.run".to_owned(), "deploy.star".to_owned())]
    );

    let report = run(
        "f.star",
        &flow("limits=limits(host_commands=[\"vm-live\"]), "),
        &others,
    );
    assert!(errors(&report).is_empty(), "{:?}", report.diagnostics);
}

#[test]
fn host_run_checks_a_named_command_too() {
    let decl = "key=\"wt\", limits=limits(host_commands=[\"approved\"]), ";
    let report = run(
        "f.star",
        &with_main("    host.run(command=\"other\")", decl),
        &Sources::new(),
    );
    let host: Vec<&Diagnostic> = errors(&report)
        .into_iter()
        .filter(|d| d.code == "host-command")
        .collect();
    assert_eq!(host.len(), 1, "{:?}", report.diagnostics);
    assert!(host[0].message.contains("other"), "{}", host[0].message);
    assert!(!report.summary.valid);

    let report = run(
        "f.star",
        &with_main("    host.run(command=\"approved\")", decl),
        &Sources::new(),
    );
    assert!(errors(&report).is_empty(), "{:?}", report.diagnostics);
}

#[test]
fn main_must_be_a_function() {
    let report = run(
        "f.star",
        "flow(name=\"x\", on=start(), main=42)\n",
        &Sources::new(),
    );
    let found = errors(&report);
    assert!(
        found
            .iter()
            .any(|d| d.code == "main-not-function" && d.message.contains("not int")),
        "{found:?}"
    );
    assert!(!report.summary.valid);
}

#[test]
fn only_api_duration_parameters_are_durations() {
    let free = with_main(
        "    prompt(\"review\", deadline=\"Friday\", timeout=\"never\", every=\"day\")",
        "key=\"wt\", ",
    );
    let report = run("f.star", &free, &Sources::new());
    assert!(
        !report.diagnostics.iter().any(|d| d.code == "duration"),
        "{:?}",
        report.diagnostics
    );
    let bad = with_main(
        "    ask.host(text=\"x\", choices={\"a\": \"A\"}, deadline=\"Friday\", default=\"a\")",
        "key=\"wt\", ",
    );
    let report = run("f.star", &bad, &Sources::new());
    let found: Vec<&Diagnostic> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == "duration")
        .collect();
    assert_eq!(found.len(), 1, "{:?}", report.diagnostics);
    assert!(
        found[0].message.starts_with("ask.host"),
        "{}",
        found[0].message
    );
}

#[test]
fn a_variable_timeout_counts_as_given() {
    let body = "    limit = \"1h\"\n    t = task.send(to=agent, text=\"x\")\n    task.wait_finished(t, timeout=limit)\n    task.wait_finished(t, timeout=None)\n    task.wait_finished(t)";
    let report = run("f.star", &with_main(body, "key=\"wt\", "), &Sources::new());
    let warned: Vec<u32> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == "wait-without-timeout")
        .map(|d| d.range.line)
        .collect();
    assert_eq!(warned, vec![5, 6], "{:?}", report.diagnostics);
}

#[test]
fn an_ignored_divergence_makes_the_flow_invalid() {
    let text = deliver_with_limits();
    let test = "def test_ignores():\n    run_flow(inputs={\"worktree\": fake.worktree(), \"agent\": fake.agent()}, script=[expect(\"checks.run\")])\n";
    let report = check(
        &CheckRequest {
            path: "deliver.star",
            text: &text,
            test_text: Some(test),
            run_tests: true,
            others: &Sources::new(),
        },
        &NoWorkspaceChecks,
    );
    let failed = errors(&report);
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!((failed[0].stage, failed[0].range.line), (Stage::Test, 2));
    assert!(
        failed[0].message.contains("run_flow diverged"),
        "{}",
        failed[0].message
    );
    assert!(!report.summary.valid);
}

#[test]
fn main_parameters_follow_the_evaluators_choice_of_event() {
    let valid = [
        // A start() flow may still take event; it gets None.
        "def main(event):\n    return event\n\nflow(name=\"m\", on=start(), main=main)\n",
        // A triggered flow need not take event.
        "def main():\n    return 1\n\nflow(name=\"m\", on=card.moved(to=\"review\"), main=main)\n",
    ];
    for text in valid {
        let report = run("f.star", text, &Sources::new());
        assert!(
            !report
                .diagnostics
                .iter()
                .any(|d| d.code == "main-parameters"),
            "{text}: {:?}",
            report.diagnostics
        );
    }
}

#[test]
fn a_broken_loaded_file_is_a_syntax_error_in_its_path() {
    let others = Sources::from([(
        "lib.star".to_owned(),
        "x = 1\ndef f(:\n    pass\n".to_owned(),
    )]);
    let text = "load(\"lib.star\", \"x\")\ndef main():\n    return x\n\nflow(name=\"m\", on=start(), main=main)\n";
    let report = run("f.star", text, &others);
    let syntax: Vec<&Diagnostic> = report
        .diagnostics
        .iter()
        .filter(|d| d.stage == Stage::Syntax)
        .collect();
    assert_eq!(syntax.len(), 1, "{:?}", report.diagnostics);
    assert_eq!(
        (
            syntax[0].path.as_str(),
            syntax[0].range.line,
            syntax[0].range.column
        ),
        ("lib.star", 2, 7),
        "{:?}",
        syntax[0]
    );
    assert_eq!(syntax[0].severity, Severity::Error);
    assert!(!report.summary.valid);
}

#[test]
fn a_test_stage_past_its_deadline_is_a_test_diagnostic() {
    let text = deliver_with_limits();
    let sources = Sources::from([("deliver.star".to_owned(), text)]);
    let mut out = Vec::new();
    let limits = Limits {
        deadline: Some(Instant::now()),
        ..Limits::default()
    };
    let results = test_stage("deliver.star", DELIVER_TEST, &sources, limits, &mut out);
    assert_eq!(results.len(), 5);
    assert_eq!(out.len(), 5, "{out:?}");
    for diagnostic in &out {
        assert_eq!(
            (
                diagnostic.stage,
                diagnostic.severity,
                diagnostic.path.as_str()
            ),
            (Stage::Test, Severity::Error, "deliver_test.star")
        );
        assert!(
            diagnostic.message.contains(": deadline"),
            "{}",
            diagnostic.message
        );
    }
}

/// The book's introductory flow (`docs/src/workspace/flows.md`, its first Starlark block)
/// passes the whole pipeline and does what the chapter says: it reads only the event, so it
/// works after the land removed the worktree.
#[test]
fn the_books_introductory_flow_is_valid_and_reads_only_the_event() {
    let book = include_str!("../../../../docs/src/workspace/flows.md");
    let (_, rest) = book.split_once("```python\n").unwrap();
    let (text, _) = rest.split_once("```").unwrap();
    let tests = r#"
def test_announces_the_landed_tip():
    landed = fake.event(kind="worktree.landed", source="workspace", actor="flow:deliver#3",
                        worktree=fake.worktree(name="", head="0123456789abcdef"))
    r = run_flow(inputs={}, event=landed, script=[expect("notify.host")])
    assert_eq(r.status, "done", msg=r.error)
    assert_eq(r.calls, ["notify.host"])
    assert_eq(r.args[0]["text"], "flow:deliver#3 landed 0123456")

def test_an_event_without_a_worktree_does_nothing():
    r = run_flow(inputs={}, event=fake.event(kind="worktree.landed"), script=[])
    assert_eq(r.status, "done", msg=r.error)
    assert_eq(r.calls, [])
"#;
    let report = check(
        &CheckRequest {
            path: "announce.star",
            text,
            test_text: Some(tests),
            run_tests: true,
            others: &Sources::new(),
        },
        &NoWorkspaceChecks,
    );
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    assert_eq!(report.tests.len(), 2);
    assert!(report.tests.iter().all(|t| t.passed), "{:?}", report.tests);
}

#[test]
fn schedules_the_engine_cannot_fire_are_errors() {
    let flow = |on: &str| {
        format!(
            "def main():\n    return 1\n\nZONE = \"Mars/Olympus\"\n\nflow(name=\"m\", on={on}, main=main)\n"
        )
    };
    let schedule_errors = |on: &str| -> Vec<String> {
        run("f.star", &flow(on), &Sources::new())
            .diagnostics
            .into_iter()
            .filter(|d| d.code == "schedule")
            .inspect(|d| assert_eq!((d.stage, d.severity), (Stage::Workspace, Severity::Error)))
            .map(|d| d.message)
            .collect()
    };
    let bad_calendar = schedule_errors("schedule(at=\"Someday 25:00\")");
    assert_eq!(bad_calendar.len(), 1, "{bad_calendar:?}");
    assert!(bad_calendar[0].starts_with("schedule(at=\"Someday 25:00\") is not a calendar"));
    // An evaluated zone, not a literal: the declaration is what is checked.
    let bad_zone = schedule_errors("schedule(at=\"09:00\", timezone=ZONE)");
    assert_eq!(bad_zone.len(), 1, "{bad_zone:?}");
    assert!(bad_zone[0].starts_with("schedule(timezone=\"Mars/Olympus\") is not a time zone"));
    assert_eq!(
        schedule_errors("schedule()"),
        ["schedule() needs at= or every=; it would never fire"]
    );
    let every = "\"1\" + \"fortnight\"";
    let computed = schedule_errors(&format!("schedule(every={every})"));
    assert_eq!(computed.len(), 1, "{computed:?}");
    assert!(
        schedule_errors("schedule(at=\"Mon..Fri 09:00\", timezone=\"Europe/Berlin\")").is_empty()
    );
    assert!(schedule_errors("[start(), schedule(every=\"1h\")]").is_empty());
    // A literal duration is the call's `duration` diagnostic, not a second one here.
    let literal = run("f.star", &flow("schedule(every=\"soon\")"), &Sources::new());
    assert!(literal.diagnostics.iter().all(|d| d.code != "schedule"));
    assert!(literal.diagnostics.iter().any(|d| d.code == "duration"));
}
