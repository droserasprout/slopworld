//! What a task's recipient reads from the update commands. Requests and task selection are
//! covered with the other commands in `slopctl/tests.rs`.
use super::*;

#[test]
fn a_wait_prints_changes_and_not_the_state_it_already_printed() {
    let mut progress = WaitProgress::new("t-1");
    assert_eq!(
        progress.report("queued", None).unwrap(),
        "Waiting for task t-1: queued. Changes print here; do not poll."
    );
    assert_eq!(progress.report("queued", None), None);
    assert_eq!(
        progress.report("working", None).unwrap(),
        "Task t-1: working (0 s elapsed)"
    );
    let outage = progress
        .report("daemon unreachable", Some("refused"))
        .unwrap();
    assert!(outage.contains("daemon unreachable (refused; "), "{outage}");
    assert_eq!(progress.report("daemon unreachable", Some("refused")), None);
}

#[test]
fn accept_explains_how_to_report_on_a_task_without_result_fields() {
    assert_eq!(
        reporting(&json!({"id": "t-7", "status": "accepted", "body": "Fix it."})),
        "Report on this task:\n\
         - `slopctl task progress --id t-7 \"NOTE\"` when something worth knowing happens\n\
         - `slopctl task finish --id t-7 \"RESULT\"` when it is done\n\
         - `slopctl task fail --id t-7 \"REASON\"` when it cannot be done\n\
         If the project checks finished work, a failure comes back as your next message: fix \
         it and finish again.\n\
         If no \"SlopWorld briefing\" is in your context, run `slopctl prime` and follow it.\n"
    );
}

#[test]
fn accept_lists_every_declared_field_quoted_for_a_shell() {
    let text = reporting(&json!({"id": "t-7", "result": [
        {"name": "summary", "kind": "text"},
        {"name": "count", "kind": "int", "choices": []},
        {"name": "verdict", "kind": "choice", "choices": ["approve", "don't; rm\n"]},
    ]}));
    assert!(
        text.contains(
            "- `slopctl task finish --id t-7 --field summary='VALUE' --field count='VALUE' \
             --field verdict='approve|don'\\''t; rm\\n' \"RESULT\"` when it is done; every \
             field is required\n"
        ),
        "{text}"
    );
}

#[test]
fn an_update_prints_only_the_tasks_header_and_that_checks_run() {
    let task = |status: &str| {
        json!({
            "id": "t-7", "from": "lead", "to": "agent", "status": status,
            "body": "Long body.", "note": "Halfway.", "result": [{"name": "x", "kind": "text"}]
        })
    };
    let text = updated(&task("working"));
    assert!(
        text.starts_with("t-7  lead -> agent  [working]  ") && text.lines().count() == 1,
        "{text}"
    );
    let text = updated(&task("checking"));
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines[0].contains("[checking]"), "{text}");
    assert_eq!(
        lines[1..],
        ["Checks are running; a failure comes back as your next message."]
    );
}

#[test]
fn both_apps_send_the_turn_id_and_claude_reports_background_work() {
    for key in ["session_crons", "background_tasks"] {
        let body = hook_request(
            &json!({"prompt_id":"p",key:[{}],"hook_event_name":"Stop","last_assistant_message":"paused"}),
            "task",
        );
        assert_eq!(body["turn"], "p");
        assert_eq!(body["background"], true);
    }
    let body = hook_request(
        &json!({"turn_id":"t","hook_event_name":"Stop","last_assistant_message":"done"}),
        "task",
    );
    assert_eq!(body["turn"], "t");
    assert_eq!(body["message"], "done");
    assert_eq!(body["background"], false);
}

#[test]
fn worker_start_is_silent_and_compaction_restores_the_whole_prompt() {
    let start = |source: &str| json!({"hook_event_name":"SessionStart","source":source});
    assert_eq!(
        hook_output(&start("startup"), Some("task"), |_| panic!()).unwrap(),
        None
    );
    assert_eq!(
        hook_output(&start("compact"), Some("task"), |body| {
            assert_eq!(body["task"], "task");
            Ok(json!({"prompt":"the task\n\nfull instructions"}))
        })
        .unwrap()
        .as_deref(),
        Some("the task\n\nfull instructions")
    );
}

#[test]
fn hooks_retry_unavailability_but_return_refusals_immediately() {
    use crate::tests::http_fixture::{serve, serve_sequence};
    assert!(hook_budget("UserPromptSubmit") < Duration::from_secs(15));
    assert!(hook_budget("Stop") > hook_budget("UserPromptSubmit"));
    let body = hook_request(&json!({"hook_event_name":"Stop","turn_id":"t"}), "task");
    let (endpoint, server) = serve_sequence(vec![
        (
            "503 Service Unavailable",
            r#"{"error":"restarting"}"#.into(),
        ),
        ("200 OK", r#"{"retry":"fields"}"#.into()),
    ]);
    let reply = post_hook(&endpoint, "worker", &body).unwrap();
    assert_eq!(reply["retry"], "fields");
    let requests = server.join().unwrap().unwrap();
    assert_eq!(requests.matches("POST /api/worker-turn").count(), 2);
    assert_eq!(
        requests.matches(body["delivery"].as_str().unwrap()).count(),
        2
    );
    for status in ["401 Unauthorized", "403 Forbidden"] {
        let (endpoint, server) = serve(status, r#"{"error":"denied"}"#);
        let error = post_hook(&endpoint, "worker", &body).unwrap_err();
        assert!(error.contains("denied"), "{error}");
        server.join().unwrap().unwrap();
    }
}
