use super::*;
use crate::cli::{Command, parse_command};
use crate::commands::RemoteCommand;
use crate::tests::http_fixture::{serve, serve_sequence};

const SOURCE: &str = r#"{"summary":{"project":"p-1","name":"deliver","mode":"off","hash":"h1",
  "inputs":[{"name":"worktree","kind":"worktree"},
            {"name":"agent","kind":"agent","default_json":"\"attached\""}]},
  "text":"flow()"}"#;
const LIST: &str =
    r#"{"flows":[{"project":"p-1","name":"deliver"},{"project":"p-2","name":"triage"}]}"#;

fn flow_command(text: &str) -> FlowArgs {
    let words: Vec<String> = text.split_whitespace().map(str::to_owned).collect();
    match parse_command(&words).unwrap() {
        Command::Remote(RemoteCommand::Flow(args)) => args,
        other => panic!("expected a flow command, got {other:?}"),
    }
}

/// The JSON body the fixture appended to one recorded request.
fn body_of(request: &str) -> Value {
    serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap()
}

/// Recorded requests, one per element.
fn requests(recorded: &str) -> Vec<&str> {
    let mut starts: Vec<usize> = ["GET ", "POST ", "PUT ", "DELETE "]
        .iter()
        .flat_map(|method| {
            recorded
                .match_indices(method)
                .filter(|(at, _)| {
                    recorded
                        .get(..*at)
                        .is_some_and(|before| before.is_empty() || before.ends_with(['}', '\n']))
                })
                .map(|(at, _)| at)
        })
        .collect();
    starts.sort_unstable();
    starts.dedup();
    starts
        .iter()
        .enumerate()
        .filter_map(|(n, start)| {
            recorded.get(*start..starts.get(n + 1).copied().unwrap_or(recorded.len()))
        })
        .collect()
}

fn flow_dir(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in files {
        std::fs::write(dir.path().join(name), text).unwrap();
    }
    dir
}

#[test]
fn start_takes_inputs_as_flags_after_the_name_and_options_before_it() {
    assert_eq!(
        flow_command("flow start --project p deliver --worktree wt-a --agent=me"),
        FlowArgs::Start {
            project: Some("p".into()),
            name: "deliver".into(),
            inputs: vec!["--worktree".into(), "wt-a".into(), "--agent=me".into()],
        }
    );
    assert_eq!(
        flow_command("flow dry-run --event board:4 deliver --worktree w"),
        FlowArgs::DryRun {
            project: None,
            event: Some("board:4".into()),
            name: "deliver".into(),
            inputs: vec!["--worktree".into(), "w".into()],
        }
    );
    assert_eq!(
        flow_command("flow run reassign r1 worker-2"),
        FlowArgs::Run(RunArgs::Reassign {
            id: "r1".into(),
            agent: "worker-2".into()
        })
    );
}

#[test]
fn start_resolves_the_project_reads_declared_inputs_and_fills_the_calling_agent() {
    let (endpoint, server) = serve_sequence(vec![
        ("200 OK", LIST.to_owned()),
        ("200 OK", SOURCE.to_owned()),
        (
            "200 OK",
            r#"{"id":"r1","project":"p-1","flow":"deliver","status":"running"}"#.to_owned(),
        ),
    ]);
    run(
        &endpoint,
        "worker-1",
        false,
        flow_command("flow start deliver --worktree wt-a"),
    )
    .unwrap();
    let recorded = server.join().unwrap().unwrap();
    let requests = requests(&recorded);
    assert_eq!(requests.len(), 3, "{recorded}");
    assert!(
        requests[0].starts_with("GET /api/flows HTTP/1.1"),
        "{recorded}"
    );
    assert!(
        requests[1].starts_with("GET /api/flows/p-1/deliver HTTP/1.1"),
        "{recorded}"
    );
    assert!(
        requests[2].starts_with("POST /api/flows/p-1/deliver/start HTTP/1.1"),
        "{recorded}"
    );
    let body = body_of(requests[2]);
    let inputs: Value = serde_json::from_str(body["inputs_json"].as_str().unwrap()).unwrap();
    assert_eq!(inputs, json!({"worktree": "wt-a", "agent": "worker-1"}));
}

#[test]
fn an_unknown_input_is_refused_before_anything_starts() {
    let (endpoint, server) = serve("200 OK", SOURCE);
    let error = run(
        &endpoint,
        HOST,
        false,
        flow_command("flow start --project p-1 deliver --worktree wt-a --wt x"),
    )
    .unwrap_err();
    assert!(error.contains("Flow deliver has no input --wt"), "{error}");
    let recorded = server.join().unwrap().unwrap();
    assert!(!recorded.contains("POST"), "{recorded}");
}

#[test]
fn a_name_in_several_projects_or_none_needs_the_project() {
    let (endpoint, server) = serve(
        "200 OK",
        r#"{"flows":[{"project":"p-1","name":"deliver"},{"project":"p-2","name":"deliver"}]}"#,
    );
    let error = run(&endpoint, HOST, false, flow_command("flow show deliver")).unwrap_err();
    assert_eq!(
        error,
        "Flows named deliver exist in projects p-1, p-2; pass --project."
    );
    server.join().unwrap().unwrap();
    let (endpoint, server) = serve("200 OK", LIST);
    let error = run(&endpoint, HOST, false, flow_command("flow show nope")).unwrap_err();
    assert!(error.starts_with("No flow named nope"), "{error}");
    server.join().unwrap().unwrap();
}

#[test]
fn apply_creates_a_new_flow_with_the_tests_beside_it() {
    let dir = flow_dir(&[
        ("deliver.star", "flow()"),
        ("deliver_test.star", "def test_x(): pass"),
    ]);
    let (endpoint, server) = serve_sequence(vec![
        ("404 Not Found", r#"{"error":"no flow deliver"}"#.to_owned()),
        ("200 OK", SOURCE.to_owned()),
    ]);
    run(
        &endpoint,
        HOST,
        false,
        FlowArgs::Apply {
            project: Some("p-1".into()),
            file: dir.path().join("deliver.star"),
        },
    )
    .unwrap();
    let recorded = server.join().unwrap().unwrap();
    let requests = requests(&recorded);
    assert!(
        requests[1].starts_with("POST /api/flows HTTP/1.1"),
        "{recorded}"
    );
    let body = body_of(requests[1]);
    assert_eq!(body["name"], "deliver");
    assert_eq!(body["project"], "p-1");
    assert_eq!(body["text"], "flow()");
    assert_eq!(body["test_text"], "def test_x(): pass");
    assert!(body.get("base_hash").is_none(), "{body}");
}

#[test]
fn apply_replaces_only_the_version_it_read_and_reports_a_newer_save() {
    let dir = flow_dir(&[("deliver.star", "flow()")]);
    let file = dir.path().join("deliver.star");
    let (endpoint, server) = serve_sequence(vec![
        ("200 OK", SOURCE.to_owned()),
        ("200 OK", SOURCE.to_owned()),
    ]);
    run(
        &endpoint,
        HOST,
        true,
        FlowArgs::Apply {
            project: Some("p-1".into()),
            file: file.clone(),
        },
    )
    .unwrap();
    let recorded = server.join().unwrap().unwrap();
    let body = body_of(requests(&recorded)[1]);
    assert_eq!(body["base_hash"], "h1");
    // No local tests: the saved ones are kept, not cleared.
    assert!(body.get("test_text").is_none(), "{body}");

    let (endpoint, server) = serve_sequence(vec![
        ("200 OK", SOURCE.to_owned()),
        (
            "409 Conflict",
            r#"{"error":"flow changed since h1"}"#.to_owned(),
        ),
    ]);
    let error = run(
        &endpoint,
        HOST,
        false,
        FlowArgs::Apply {
            project: Some("p-1".into()),
            file,
        },
    )
    .unwrap_err();
    assert!(
        error.starts_with("Nothing saved: flow deliver was saved again"),
        "{error}"
    );
    assert!(error.contains("flow changed since h1"), "{error}");
    server.join().unwrap().unwrap();
}

#[test]
fn local_files_must_be_flow_files_with_valid_names() {
    let dir = flow_dir(&[("deliver_test.star", ""), ("Bad.star", ""), ("x.py", "")]);
    for (file, expected) in [
        ("deliver_test.star", "holds a flow's tests"),
        ("Bad.star", "a flow name is lowercase"),
        ("x.py", "is not a NAME.star flow file"),
        ("missing.star", "reading "),
    ] {
        let error = LocalFlow::read(&dir.path().join(file)).unwrap_err();
        assert!(error.contains(expected), "{file}: {error}");
    }
    assert!(valid_name("deliver-2_x"));
    assert!(!valid_name("_x"));
    assert!(!valid_name(""));
}

#[test]
fn check_sends_the_local_text_and_tests_and_fails_on_errors() {
    let dir = flow_dir(&[("deliver.star", "flow("), ("deliver_test.star", "t")]);
    let (endpoint, server) = serve(
        "200 OK",
        r#"{"diagnostics":[{"severity":"error","stage":"syntax","message":"unexpected end","line":1,"column":6}]}"#,
    );
    let error = run(
        &endpoint,
        "agent",
        false,
        FlowArgs::Check {
            project: None,
            file: dir.path().join("deliver.star"),
        },
    )
    .unwrap_err();
    assert_eq!(error, "flow deliver: 1 error or failed test");
    let recorded = server.join().unwrap().unwrap();
    assert!(recorded.starts_with("POST /api/flows/check "), "{recorded}");
    assert_eq!(
        body_of(&recorded),
        json!({"project": "", "name": "deliver", "text": "flow(", "test_text": "t", "run_tests": true})
    );

    let (endpoint, server) = serve("200 OK", r#"{"diagnostics":[{"severity":"warning"}]}"#);
    run(
        &endpoint,
        "agent",
        false,
        FlowArgs::Check {
            project: Some("p".into()),
            file: dir.path().join("deliver.star"),
        },
    )
    .unwrap();
    server.join().unwrap().unwrap();
}

#[test]
fn test_fails_on_a_failed_flow_test() {
    let (endpoint, server) = serve(
        "200 OK",
        r#"{"tests":[{"name":"test_x","passed":false,"message":"diverged"}]}"#,
    );
    let error = run(
        &endpoint,
        HOST,
        true,
        flow_command("flow test --project p-1 deliver"),
    )
    .unwrap_err();
    assert_eq!(error, "flow deliver: 1 error or failed test");
    let recorded = server.join().unwrap().unwrap();
    assert!(
        recorded.starts_with("POST /api/flows/p-1/deliver/test "),
        "{recorded}"
    );
}

#[test]
fn enable_disable_and_dry_run_mode_send_the_mode() {
    for (command, mode) in [
        ("flow enable --project p-1 deliver", "on"),
        ("flow enable --project p-1 --dry-run deliver", "dry_run"),
        ("flow disable --project p-1 deliver", "off"),
    ] {
        let (endpoint, server) = serve(
            "200 OK",
            r#"{"project":"p-1","name":"deliver","mode":"on"}"#,
        );
        run(&endpoint, HOST, false, flow_command(command)).unwrap();
        let recorded = server.join().unwrap().unwrap();
        assert!(
            recorded.starts_with("PUT /api/flows/p-1/deliver/settings "),
            "{recorded}"
        );
        assert_eq!(body_of(&recorded), json!({"mode": mode}), "{command}");
    }
}

#[test]
fn approve_sends_the_hash_of_the_version_it_showed_and_reports_a_newer_save() {
    let (endpoint, server) = serve_sequence(vec![
        ("200 OK", SOURCE.to_owned()),
        (
            "200 OK",
            r#"{"project":"p-1","name":"deliver","mode":"off","approval":"approved"}"#.to_owned(),
        ),
    ]);
    run(
        &endpoint,
        HOST,
        false,
        flow_command("flow approve --project p-1 deliver"),
    )
    .unwrap();
    let recorded = server.join().unwrap().unwrap();
    assert_eq!(
        body_of(requests(&recorded)[1]),
        json!({"approved": true, "approved_hash": "h1"})
    );

    let (endpoint, server) = serve_sequence(vec![
        ("200 OK", SOURCE.to_owned()),
        (
            "409 Conflict",
            r#"{"error":"not the saved version"}"#.to_owned(),
        ),
    ]);
    let error = run(
        &endpoint,
        HOST,
        true,
        flow_command("flow approve --project p-1 deliver"),
    )
    .unwrap_err();
    assert!(error.starts_with("Nothing approved"), "{error}");
    server.join().unwrap().unwrap();
}

#[test]
fn dry_run_replays_a_recorded_event_and_leaves_inputs_to_it() {
    let (endpoint, server) = serve_sequence(vec![
        ("200 OK", SOURCE.to_owned()),
        ("200 OK", r#"{"outcome":"done"}"#.to_owned()),
    ]);
    run(
        &endpoint,
        HOST,
        false,
        flow_command("flow dry-run --project p-1 --event workspace:12 deliver"),
    )
    .unwrap();
    let recorded = server.join().unwrap().unwrap();
    let request = requests(&recorded)[1];
    assert!(
        request.starts_with("POST /api/flows/p-1/deliver/dry-run "),
        "{recorded}"
    );
    assert_eq!(
        body_of(request),
        json!({"outbox": "workspace", "seq": 12, "inputs_json": "{}"})
    );
    for bad in ["board", "inbox:1", "board:x"] {
        assert!(
            parse_event(bad).unwrap_err().contains("OUTBOX:SEQ"),
            "{bad}"
        );
    }
}

#[test]
fn runs_keep_the_named_flow_and_live_runs_newest_first() {
    let (endpoint, server) = serve(
        "200 OK",
        r#"{"runs":[
          {"id":"r1","flow":"deliver","status":"done","started_ms":1},
          {"id":"r2","flow":"deliver","status":"waiting","started_ms":2},
          {"id":"r3","flow":"triage","status":"running","started_ms":3},
          {"id":"r4","flow":"deliver","status":"needs_you","started_ms":4}]}"#,
    );
    run(
        &endpoint,
        HOST,
        true,
        flow_command("flow runs --project p-1 --live deliver"),
    )
    .unwrap();
    let recorded = server.join().unwrap().unwrap();
    assert!(
        recorded.starts_with("GET /api/runs?project=p-1 "),
        "{recorded}"
    );
    assert!(is_live("uncertain"));
    assert!(!is_live("cancelled"));
}

#[test]
fn run_actions_post_the_action_and_the_new_agent() {
    for (command, body) in [
        ("flow run cancel r1", json!({"action": "cancel"})),
        ("flow run retry r1", json!({"action": "retry"})),
        ("flow run skip r1", json!({"action": "skip"})),
        (
            "flow run reassign r1 worker-2",
            json!({"action": "reassign", "agent": "worker-2"}),
        ),
    ] {
        let (endpoint, server) = serve("200 OK", r#"{"id":"r1","status":"running"}"#);
        run(&endpoint, HOST, false, flow_command(command)).unwrap();
        let recorded = server.join().unwrap().unwrap();
        assert!(recorded.starts_with("POST /api/runs/r1 "), "{recorded}");
        assert_eq!(body_of(&recorded), body, "{command}");
    }
    let (endpoint, server) = serve("200 OK", r#"{"run":{"id":"r 1"}}"#);
    run(&endpoint, HOST, false, flow_command("flow run show r%1")).unwrap();
    let recorded = server.join().unwrap().unwrap();
    assert!(recorded.starts_with("GET /api/runs/r%251 "), "{recorded}");
}

#[test]
fn daemon_refusals_reach_the_caller() {
    let (endpoint, server) = serve(
        "501 Not Implemented",
        r#"{"error":"Listing flows is not implemented yet"}"#,
    );
    let error = run(&endpoint, HOST, false, flow_command("flow list")).unwrap_err();
    assert_eq!(error, "Listing flows is not implemented yet");
    server.join().unwrap().unwrap();
}
