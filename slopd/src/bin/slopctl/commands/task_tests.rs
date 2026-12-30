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

fn read(stalled: bool, held: bool) -> Value {
    let mut task = json!({"id": "t-1", "status": "accepted", "stalled": stalled});
    if held {
        task["recipient_held"] = json!("bob waits on a permission prompt");
    }
    json!({ "task": task })
}

#[test]
fn a_stall_lasts_only_when_consecutive_reads_agree_on_it() {
    let mut stall = Stall::default();
    let count = |stall: &mut Stall, v: &Value, reads: u32| (0..reads).any(|_| stall.lasted(v));
    assert!(!count(&mut stall, &read(true, false), STALLED_READS - 1));
    assert!(!stall.lasted(&read(false, false)), "the worker went on");
    assert!(!count(&mut stall, &read(true, false), STALLED_READS - 1));
    // A dialog is another stall, with a longer count of its own.
    assert!(!count(&mut stall, &read(true, true), HELD_READS - 1));
    assert!(stall.lasted(&read(true, true)));
    // A dialog of a paused worker is reported but does not count.
    assert!(!count(
        &mut Stall::default(),
        &read(false, true),
        HELD_READS * 2
    ));
    // A daemon that does not know the field never ends the wait.
    let old = json!({"task": {"status": "accepted", "worker_warning": "idle"}});
    assert!(!count(&mut Stall::default(), &old, HELD_READS * 2));
}

#[test]
fn a_stalled_wait_says_what_was_seen_and_what_to_do() {
    let mut task =
        json!({"id": "t-1", "worker_warning": "worker stopped on a provider error: Wait."});
    let text = stalled_message(&task, "t-1");
    for part in [
        "has no result: worker stopped on a provider error: Wait.\n",
        "`slopctl task followup --id t-1 TEXT`",
        "`slopctl task cancel t-1`",
        "another template",
    ] {
        assert!(text.contains(part), "{text}");
    }
    task["recipient_held"] = json!("bob waits on a permission prompt");
    assert_eq!(
        stalled_message(&task, "t-1"),
        "Task t-1 has no result yet: bob waits on a permission prompt. Ask the user to answer \
         it in that terminal, then run `slopctl task wait t-1` again."
    );
}

#[test]
fn a_wait_ends_on_a_lasting_stall_with_its_own_exit_status() {
    use crate::tests::http_fixture::serve_sequence;
    let stalled = || {
        (
            "200 OK",
            r#"{"task":{"id":"t-1","from":"a","to":"b","status":"accepted","stalled":true,"worker_warning":"worker idle"}}"#.to_owned(),
        )
    };
    let working = || {
        (
            "200 OK",
            r#"{"task":{"id":"t-1","status":"working"}}"#.to_owned(),
        )
    };
    let done = r#"{"task":{"id":"t-1","from":"a","to":"b","status":"failed"}}"#;
    let reads = STALLED_READS as usize;
    // One odd read, then an outage in the middle of a stall: neither ends the wait.
    let mut replies = vec![stalled(), working()];
    replies.extend((1..reads).map(|_| stalled()));
    replies.push((
        "503 Service Unavailable",
        r#"{"error":"restarting"}"#.into(),
    ));
    replies.extend((1..reads).map(|_| stalled()));
    replies.push(("200 OK", done.into()));
    let (endpoint, server) = serve_sequence(replies);
    let v = wait_for_task(&endpoint, "caller", "t-1", Duration::ZERO).unwrap();
    server.join().unwrap().unwrap();
    assert_eq!(v["task"]["status"], "failed");

    let (endpoint, server) = serve_sequence((0..reads).map(|_| stalled()).collect());
    let v = wait_for_task(&endpoint, "caller", "t-1", Duration::ZERO).unwrap();
    server.join().unwrap().unwrap();
    assert_eq!(v["task"]["status"], "accepted");
    let exit = wait_outcome(&v, true, "t-1").unwrap_err();
    assert_eq!(exit.status, STALLED_EXIT);
    assert!(exit.message.contains("worker idle"), "{}", exit.message);
    let ended: Value = serde_json::from_str(done).unwrap();
    assert_eq!(wait_outcome(&ended, true, "t-1"), Ok(()));
}

#[test]
fn a_provider_error_and_a_wake_up_reach_the_daemon_as_claude_reports_them() {
    let failed = json!({"prompt_id":"p","hook_event_name":"StopFailure","error":"rate_limit",
        "last_assistant_message":"API Error: 429"});
    let body = hook_request(&failed, "task");
    assert_eq!(body["event"], "StopFailure");
    assert_eq!(body["error"], "rate_limit");
    assert_eq!(body["message"], "API Error: 429");
    assert_eq!(body["background"], false);
    // Claude ignores what this hook prints, so it prints nothing.
    assert_eq!(
        hook_output(&failed, Some("task"), |_| Ok(json!({}))),
        Ok(None)
    );
    assert_eq!(hook_budget("StopFailure"), hook_budget("Stop"));
    let submit = |prompt: &str| {
        hook_request(
            &json!({"prompt_id":"p","hook_event_name":"UserPromptSubmit","prompt":prompt}),
            "task",
        )["background"]
            .clone()
    };
    assert_eq!(submit("<task-notification>\n<task-id>b1</task-id>"), true);
    assert_eq!(submit("Explain <task-notification>"), false);
}

#[test]
fn only_a_codex_stop_looks_for_running_commands() {
    let hook = |event: &str, key: &str| codex_stop(&json!({"hook_event_name": event, key: "x"}));
    assert!(hook("Stop", "turn_id"));
    assert!(!hook("Stop", "prompt_id"));
    assert!(!hook("UserPromptSubmit", "turn_id"));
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
