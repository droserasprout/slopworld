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
    handle(
        app,
        worker(),
        WorkerTurnReq {
            task: id.into(),
            turn: turn.into(),
            event: event.into(),
            message: text.into(),
            ..Default::default()
        },
    )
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
        WorkerTurnReq {
            task: id.clone(),
            turn: "a".into(),
            event: "Stop".into(),
            message: "paused".into(),
            background: true,
            ..Default::default()
        },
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
fn a_long_result_keeps_its_start_and_its_end_inside_the_utf8_byte_limit() {
    let text = bounded(format!("start {} the answer", "🍐".repeat(MAX_RESULT)));
    assert!(text.starts_with("start 🍐") && text.ends_with("🍐 the answer"));
    assert_eq!(
        text.matches("[Middle of the result cut to fit 64 KiB]")
            .count(),
        1
    );
    // Each side may lose up to three bytes of a split character, and the halves one to rounding.
    assert!(text.len() <= MAX_RESULT && text.len() > MAX_RESULT - 8);
    let fits = "x".repeat(MAX_RESULT);
    assert_eq!(bounded(fits.clone()), fits);
}

#[tokio::test]
async fn prompt_includes_instructions_checkout_and_only_the_declared_finish_command() {
    let (app, id) = setup(true).await;
    let mut task = read(&app, &id).await;
    task.turn.as_mut().unwrap().card_text = Some("card".into());
    let (text, _) = crate::application::worker_prompt::compose(
        &task,
        Some(("tree".into(), "feature".into())),
        "Project rules",
    );
    assert!(text.starts_with("task\n\ncard\n\nProject rules\n\nYou are in the worktree tree on branch feature. If you change files, commit them there."));
    assert!(text.contains("ask for it in that message and stop."));
    assert_eq!(text.matches("slopctl").count(), 1);
    assert!(text.contains(&command(&task)));
    task.worker.as_mut().unwrap().durable = false;
    task.result.clear();
    task.turn.as_mut().unwrap().card_text = None;
    let (short, _) = crate::application::worker_prompt::compose(&task, None, "");
    assert!(short.starts_with("task\n\nYour last message"));
    assert!(short.ends_with("choose and say what you assumed."));
    assert!(!short.contains("slopctl"));
}

#[tokio::test]
async fn restart_skips_the_accepted_prompt_and_compaction_can_still_read_it() {
    let (app, id) = setup(false).await;
    let key = id.clone();
    let accepted = app
        .sessions
        .task_store()
        .run(move |tasks| tasks.accept_worker(&key, "worker", "first prompt".into(), 0))
        .await
        .unwrap();
    assert_eq!(accepted.status, Status::Accepted);
    let mut session = crate::config::SessionCfg::named("worker");
    session.task_id = id.clone();
    session.worker = true;
    session.state_id = "worker".into();
    assert!(
        crate::application::worker_prompt::initial(&app.sessions, &session)
            .await
            .unwrap()
            .is_none()
    );
    send(&app, &id, "a", "UserPromptSubmit", "").await;
    assert_eq!(read(&app, &id).await.turn.unwrap().prompt, "first prompt");
}

#[tokio::test]
async fn exit_restores_the_previous_answer_only_before_the_followup_submit() {
    for submitted in [false, true] {
        let (app, id) = setup(false).await;
        send(&app, &id, "a", "UserPromptSubmit", "").await;
        send(&app, &id, "a", "Stop", "previous").await;
        let key = id.clone();
        app.sessions
            .task_store()
            .run(move |tasks| tasks.reopen_for_followup(&key, "worker", "host"))
            .await
            .unwrap();
        if submitted {
            send(&app, &id, "b", "UserPromptSubmit", "").await;
            assert_eq!(read(&app, &id).await.status, Status::Accepted);
        }
        let task = app
            .sessions
            .task_store()
            .run(move |tasks| tasks.fail_worker(&id, "worker", "exited".into()))
            .await
            .unwrap()
            .unwrap();
        if submitted {
            assert_eq!(task.status, Status::Failed);
            assert_eq!(task.note.as_deref(), Some("exited"));
        } else {
            assert_eq!(task.status, Status::Done);
            assert!(task.note.unwrap().contains("previous"));
        }
    }
}

#[tokio::test]
async fn empty_stop_explains_the_missing_message() {
    let (app, id) = setup(false).await;
    send(&app, &id, "a", "UserPromptSubmit", "").await;
    send(&app, &id, "a", "Stop", "").await;
    let task = read(&app, &id).await;
    assert_eq!(task.status, Status::Done);
    assert_eq!(
        task.note.as_deref(),
        Some("The worker returned no message.")
    );
}

#[tokio::test]
async fn detached_checkout_names_only_the_worktree() {
    let (app, id) = setup(false).await;
    let (text, _) = crate::application::worker_prompt::compose(
        &read(&app, &id).await,
        Some(("tree".into(), "HEAD".into())),
        "",
    );
    assert!(text.contains("You are in the worktree tree. If you change files, commit them there."));
}

#[tokio::test]
async fn replaying_a_lost_stop_reply_repeats_the_reminder_without_failing() {
    let (app, id) = setup(true).await;
    send(&app, &id, "a", "UserPromptSubmit", "").await;
    let mut stop = WorkerTurnReq {
        task: id.clone(),
        event: "Stop".into(),
        turn: "a".into(),
        delivery: "first".into(),
        ..Default::default()
    };
    let first = handle(&app, worker(), stop.clone()).await.unwrap();
    assert!(first.is_some());
    assert_eq!(handle(&app, worker(), stop.clone()).await.unwrap(), first);
    assert!(!read(&app, &id).await.status.is_terminal());
    stop.delivery = "next".into();
    handle(&app, worker(), stop).await.unwrap();
    assert_eq!(read(&app, &id).await.status, Status::Failed);
}

#[tokio::test]
async fn compact_prompt_keeps_the_ending_and_the_full_snapshot_is_available_only_while_open() {
    use super::super::worker_prompt::{compose, reprint};
    use crate::shared::briefing::BRIEFING_LIMIT;
    let (app, id) = setup(true).await;
    let mut task = read(&app, &id).await;
    task.body = "🍐".repeat(7000);
    task.turn.as_mut().unwrap().card_text = Some("card snapshot".into());
    let (text, closing) = compose(
        &task,
        Some(("tree".into(), "feature".into())),
        "project snapshot",
    );
    let key = id.clone();
    let saved = text.clone();
    let accepted = app
        .sessions
        .task_store()
        .run(move |tasks| tasks.accept_worker(&key, "worker", saved, closing))
        .await
        .unwrap();
    let preview = reprint(accepted.clone(), "worker", false).unwrap();
    assert!(preview.encode_utf16().count() <= BRIEFING_LIMIT);
    assert!(preview.starts_with("🍐"));
    assert!(preview.contains("slopctl worker-prompt"));
    assert!(preview.ends_with(text.get(closing..).unwrap()));
    assert!(text.contains("card snapshot\n\nproject snapshot"));
    assert_eq!(reprint(accepted.clone(), "worker", true), Some(text));
    assert_eq!(reprint(accepted, "host", true), None);
    send(&app, &id, "a", "UserPromptSubmit", "").await;
    send(&app, &id, "a", "Stop", "missing").await;
    send(&app, &id, "a", "Stop", "still missing").await;
    let ended = read(&app, &id).await;
    assert_eq!(ended.status, Status::Failed);
    assert_eq!(reprint(ended.clone(), "worker", false), None);
    assert_eq!(reprint(ended, "worker", true), None);
}

#[tokio::test]
async fn oversized_choice_lists_leave_the_entire_finish_command_in_the_preview() {
    use super::super::worker_prompt::{compose, reprint};
    let (app, id) = setup(true).await;
    let mut task = read(&app, &id).await;
    task.result.first_mut().unwrap().choices = (0..3000).map(|i| format!("choice{i}")).collect();
    let (text, closing) = compose(&task, None, "");
    assert!(text.contains("choice2999"));
    let turn = task.turn.as_mut().unwrap();
    turn.prompt = text.clone();
    turn.closing_start = closing;
    let preview = reprint(task, "worker", false).unwrap();
    assert!(preview.encode_utf16().count() <= crate::shared::briefing::BRIEFING_LIMIT);
    assert!(preview.ends_with(text.get(closing..).unwrap()));
    assert!(preview.contains("--field answer='VALUE'"));
}
