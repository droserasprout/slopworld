use super::*;
use crate::tasks::{TaskOptions, WorkerTask, result::parse_declaration};

fn worker() -> Participant {
    Participant::named("worker".into())
}

async fn setup(fields: bool) -> (Application, String) {
    let app = crate::application::test_application(Default::default());
    let task = app
        .sessions
        .task_store()
        .run(move |tasks| {
            tasks.create_with(
                Participant::named("host".into()),
                worker(),
                "task".into(),
                Some(WorkerTask {
                    session: "worker".into(),
                    parent: "host".into(),
                    durable: true,
                }),
                TaskOptions {
                    raw: true,
                    result: if fields {
                        vec![parse_declaration("answer=yes|no")?]
                    } else {
                        vec![]
                    },
                    ..Default::default()
                },
            )
        })
        .await
        .unwrap();
    (app, task.id)
}

async fn read(app: &Application, id: &str) -> Task {
    app.sessions
        .task_store()
        .task_any_async(id)
        .await
        .unwrap()
        .unwrap()
}

async fn send(app: &Application, id: &str, turn: &str, event: &str, text: &str) -> Option<String> {
    handle(app, worker(), id, turn.into(), event, text.into(), false)
        .await
        .unwrap()
}

#[tokio::test]
async fn only_a_matching_stop_replaces_the_result_after_reopen() {
    let (app, id) = setup(false).await;
    send(&app, &id, "a", "UserPromptSubmit", "").await;
    send(&app, &id, "a", "Interrupt", "").await;
    send(&app, &id, "a", "StopFailure", "").await;
    assert!(!read(&app, &id).await.status.is_terminal());
    send(&app, &id, "b", "UserPromptSubmit", "").await;
    send(&app, &id, "a", "Stop", "old").await;
    assert!(!read(&app, &id).await.status.is_terminal());
    send(&app, &id, "b", "Stop", "Which?").await;
    send(&app, &id, "c", "UserPromptSubmit", "").await;
    send(&app, &id, "c", "Stop", "chat").await;
    assert_eq!(read(&app, &id).await.note.as_deref(), Some("Which?"));
    let key = id.clone();
    app.sessions
        .task_store()
        .run(move |tasks| tasks.reopen_for_followup(&key, "worker", "host"))
        .await
        .unwrap();
    send(&app, &id, "b", "Stop", "late").await;
    assert_eq!(read(&app, &id).await.status, Status::Queued);
    send(&app, &id, "d", "UserPromptSubmit", "").await;
    send(&app, &id, "d", "Stop", "new\nanswer").await;
    assert_eq!(read(&app, &id).await.note.as_deref(), Some("new\nanswer"));
}

#[tokio::test]
async fn missing_fields_get_one_continuation_then_fail_with_the_answer() {
    let (app, id) = setup(true).await;
    send(&app, &id, "a", "UserPromptSubmit", "").await;
    assert!(
        send(&app, &id, "a", "Stop", "first")
            .await
            .unwrap()
            .contains("--field answer='yes|no'")
    );
    send(&app, &id, "b", "UserPromptSubmit", "").await;
    send(&app, &id, "b", "Stop", "missing").await;
    let task = read(&app, &id).await;
    assert_eq!(task.status, Status::Failed);
    assert_eq!(task.note.as_deref(), Some("missing"));
}

#[tokio::test]
async fn background_work_holds_the_answer_until_ten_minutes_of_idle_or_a_real_stop() {
    let (app, id) = setup(false).await;
    send(&app, &id, "a", "UserPromptSubmit", "").await;
    handle(
        &app,
        worker(),
        &id,
        "a".into(),
        "Stop",
        "paused".into(),
        true,
    )
    .await
    .unwrap();
    let task = read(&app, &id).await;
    assert!(!task.status.is_terminal());
    let turn = task.turn.unwrap();
    assert_eq!(turn.pending.as_deref(), Some("paused"));
    let t = turn.stopped_ms;
    assert!(!expired(t, t + 1, t + 600_000));
    assert!(expired(t, t + 1, t + 600_001));
    send(&app, &id, "a", "Stop", "ready").await;
    assert!(expire(&app, &id, t).await.unwrap());
    assert_eq!(read(&app, &id).await.note.as_deref(), Some("ready"));
}

#[tokio::test]
async fn an_endless_background_job_returns_the_held_answer_after_idle() {
    let (app, id) = setup(false).await;
    let mut session = crate::config::SessionCfg::named("worker");
    session.worker = true;
    session.state_id = "worker".into();
    session.task_id = id.clone();
    app.sessions.register_temporary_worker(&session).await;
    app.sessions.mark_running_for_test("worker").await;
    let task = read(&app, &id).await;
    save(
        &app,
        &task,
        WorkerTurn {
            id: "turn".into(),
            pending: Some("the held answer".into()),
            stopped_ms: 1,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(expire(&app, &id, 1).await.unwrap());
    let result = read(&app, &id).await;
    assert_eq!(result.status, Status::Done);
    assert_eq!(result.note.as_deref(), Some("the held answer"));
}

#[test]
fn truncation_keeps_the_marker_inside_the_utf8_byte_limit() {
    let text = bounded("🍐".repeat(MAX_TEXT));
    assert!(text.ends_with("[Result truncated at 16 KiB]"));
    assert!(text.len() <= MAX_TEXT && text.len() > MAX_TEXT - 4);
}
