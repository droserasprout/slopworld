use super::*;
use crate::tests::http_fixture::serve;

#[test]
fn run_posts_the_selection_and_reports_queued_and_not_needed_checks() {
    let (endpoint, server) = serve(
        "200 OK",
        r#"{"runs":[{"id":"r1","check":"client","status":"queued"}],"not_needed":["daemon"]}"#,
    );
    run(
        &endpoint,
        "agent",
        false,
        CheckArgs::Run {
            project: None,
            worktree: Some("feature x".into()),
            check: None,
            wait: false,
        },
    )
    .unwrap();
    let request = server.join().unwrap().unwrap();
    assert!(
        request.starts_with("POST /api/checks HTTP/1.1\r\n"),
        "{request}"
    );
    let body: Value = serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(
        body,
        json!({"project": "", "worktree": "feature x", "check": ""})
    );
    let reply =
        json!({"runs":[{"id":"r1","check":"client","status":"queued"}],"not_needed":["daemon"]});
    assert_eq!(
        render_started(&reply),
        "r1  client  queued\nNot needed: daemon\nFollow them with `slopctl check list`."
    );
    assert_eq!(
        render_started(&json!({"not_needed": ["daemon"]})),
        "Not needed: daemon\nNo check needed."
    );
}

#[test]
fn listed_runs_show_status_commit_dirtiness_failures_and_changed_inputs() {
    let text = render_runs(vec![
        json!({"id": "r2", "check": "client", "status": "failed", "head": "abcdef1234", "tree": "t", "exit": 101}),
        json!({"id": "r1", "check": "daemon", "status": "passed", "head": "1234567890", "tree": "",
            "inputs_changed": true}),
        json!({"id": "r0", "check": "daemon", "status": "queued"}),
    ]);
    assert_eq!(
        text,
        "r2  client       failed      abcdef1  exit 101\n\
         r1  daemon       passed      1234567 dirty  (the branch changed the check itself)\n\
         r0  daemon       queued      "
            .trim_end()
    );
    assert_eq!(render_runs(Vec::new()), "No check runs.");
}

#[test]
fn log_reads_the_run_by_id() {
    let (endpoint, server) = serve("200 OK", r#"{"text":"ok\n","truncated":true}"#);
    run(
        &endpoint,
        "agent",
        false,
        CheckArgs::Log { run: "r 1".into() },
    )
    .unwrap();
    let request = server.join().unwrap().unwrap();
    assert!(
        request.starts_with("GET /api/checks/r%201/log HTTP/1.1\r\n"),
        "{request}"
    );
}
