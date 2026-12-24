//! What a task's recipient reads from the update commands. Requests and task selection are
//! covered with the other commands in `slopctl/tests.rs`.
use super::*;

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
