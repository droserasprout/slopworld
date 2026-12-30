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

/// One hook report of Claude's background work or of a provider error.
async fn report(app: &Application, id: &str, turn: &str, event: &str, text: &str, error: &str) {
    handle(
        app,
        worker(),
        WorkerTurnReq {
            task: id.into(),
            turn: turn.into(),
            event: event.into(),
            message: text.into(),
            background: error.is_empty(),
            error: error.into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
}

async fn turn(app: &Application, id: &str) -> WorkerTurn {
    read(app, id).await.turn.unwrap()
}

#[tokio::test]
async fn a_provider_error_keeps_the_task_open_with_its_reason_until_the_next_turn() {
    let (app, id) = setup(false).await;
    send(&app, &id, "a", "UserPromptSubmit", "").await;
    let text = "API Error:\n rejected\u{1b} (429)";
    for _ in 0..2 {
        report(&app, &id, "a", "StopFailure", text, "rate_limit").await;
    }
    let task = read(&app, &id).await;
    assert!(!task.status.is_terminal());
    let warning = idle_warning(&task, 0, task.updated_ms).unwrap();
    assert!(warning.stalled);
    assert_eq!(
        warning.text,
        "worker stopped on a provider error: rate_limit: API Error: rejected (429)"
    );
    send(&app, &id, "b", "UserPromptSubmit", "").await;
    assert_eq!(turn(&app, &id).await.error, None);
    // The failure of an older turn says nothing about this one.
    report(&app, &id, "a", "StopFailure", "late", "server_error").await;
    assert_eq!(turn(&app, &id).await.error, None);
    send(&app, &id, "b", "Stop", "answer").await;
    // Nor does one after the end touch the result.
    report(&app, &id, "b", "StopFailure", "late", "server_error").await;
    let task = read(&app, &id).await;
    assert_eq!(task.status, Status::Done);
    assert_eq!(task.note.as_deref(), Some("answer"));
}

#[tokio::test]
async fn a_provider_error_after_background_work_stalls_and_never_answers_with_the_pause() {
    let (app, id) = setup(false).await;
    send(&app, &id, "a", "UserPromptSubmit", "").await;
    report(&app, &id, "a", "Stop", "waiting for the tests", "").await;
    let paused_at = turn(&app, &id).await.stopped_ms;
    // Claude submits the notification of the finished work itself, as a new turn.
    report(&app, &id, "b", "UserPromptSubmit", "", "").await;
    report(&app, &id, "b", "StopFailure", "API Error", "overloaded").await;
    let task = read(&app, &id).await;
    assert!(!task.status.is_terminal() && !paused(&task));
    let warning = idle_warning(&task, 0, task.updated_ms).unwrap();
    assert!(
        warning.stalled && warning.text.contains("overloaded: API Error"),
        "{warning:?}"
    );
    // The watch on the pause ends without a result.
    assert!(expire(&app, &id, paused_at).await.unwrap());
    assert!(!read(&app, &id).await.status.is_terminal());
    // Other background work may still wake the worker, and that turn can answer.
    report(&app, &id, "c", "UserPromptSubmit", "", "").await;
    send(&app, &id, "c", "Stop", "answer").await;
    assert_eq!(read(&app, &id).await.note.as_deref(), Some("answer"));
}

#[tokio::test]
async fn a_failed_turn_with_new_instructions_does_not_answer_with_the_old_message() {
    let (app, id) = setup(false).await;
    send(&app, &id, "a", "UserPromptSubmit", "").await;
    report(&app, &id, "a", "Stop", "paused", "").await;
    send(&app, &id, "b", "UserPromptSubmit", "").await;
    report(&app, &id, "b", "StopFailure", "API Error", "overloaded").await;
    let task = read(&app, &id).await;
    assert!(!paused(&task));
    assert!(idle_warning(&task, 0, task.updated_ms).unwrap().stalled);
}

#[test]
fn a_delivered_followup_drops_the_error_and_the_answer_of_the_turn_before() {
    let mut turn = WorkerTurn {
        id: "a".into(),
        reminded: true,
        pending: Some("paused".into()),
        error: Some("rate_limit".into()),
        ..Default::default()
    };
    turn.expect_followup(true);
    assert!(turn.mailbox && turn.reminded && turn.id.is_empty());
    assert_eq!((turn.pending, turn.error), (None, None));
}

#[tokio::test]
async fn finished_background_work_does_not_pass_for_a_followup_about_another_task() {
    let (app, id) = setup(false).await;
    let task = read(&app, &id).await;
    let mailbox = WorkerTurn {
        mailbox: true,
        ..Default::default()
    };
    save(&app, &task, mailbox).await.unwrap();
    report(&app, &id, "wake", "UserPromptSubmit", "", "").await;
    let bound = turn(&app, &id).await;
    assert!(bound.mailbox && bound.id == "wake");
    send(&app, &id, "other", "UserPromptSubmit", "").await;
    send(&app, &id, "other", "Stop", "about the other task").await;
    report(&app, &id, "other", "StopFailure", "API Error", "overloaded").await;
    let task = read(&app, &id).await;
    assert!(!task.status.is_terminal());
    assert_eq!(task.turn.unwrap().error, None);
}

#[tokio::test]
async fn only_an_idle_worker_that_took_its_prompt_stalls_after_the_short_wait() {
    let (app, id) = setup(false).await;
    let mut task = read(&app, &id).await;
    let start = task.updated_ms;
    let stalled = |task: &Task, idle| idle_warning(task, 0, start + idle).map(|w| w.stalled);
    assert_eq!(stalled(&task, WARN_MS - 1), None);
    assert_eq!(stalled(&task, WARN_MS), Some(false), "still starting");
    assert_eq!(stalled(&task, START_MS), Some(true));
    task.turn.as_mut().unwrap().id = "a".into();
    assert_eq!(stalled(&task, WARN_MS - 1), None);
    assert_eq!(stalled(&task, WARN_MS), Some(true));
    // Output restarts the idle time.
    assert_eq!(idle_warning(&task, start + 1, start + WARN_MS), None);
    // A dialog stalls the task at once, unless a pending answer will settle it.
    assert!(super::stalled(&task, None, true) && !super::stalled(&task, None, false));
    task.turn.as_mut().unwrap().pending = Some("paused".into());
    assert_eq!(stalled(&task, START_MS), Some(false));
    assert!(!super::stalled(&task, None, true));
    task.status = Status::Checking;
    assert!(warning(&app, &task).await.is_none() && !paused(&task));
}

/// A Codex Stop with commands still running.
async fn stop_codex(app: &Application, id: &str, text: &str, running: &[&str]) -> Option<String> {
    stop_codex_turn(app, id, "a", text, running).await
}

async fn stop_codex_turn(
    app: &Application,
    id: &str,
    turn: &str,
    text: &str,
    running: &[&str],
) -> Option<String> {
    let request = WorkerTurnReq {
        task: id.into(),
        turn: turn.into(),
        event: "Stop".into(),
        message: text.into(),
        running: running.iter().map(|&command| command.into()).collect(),
        ..Default::default()
    };
    handle(app, worker(), request).await.unwrap()
}

#[tokio::test]
async fn running_commands_hold_a_stop_once_per_turn() {
    let (app, id) = setup(false).await;
    send(&app, &id, "a", "UserPromptSubmit", "").await;
    let asked = stop_codex(&app, &id, "PAUSED", &["sleep 75", "npm run dev"])
        .await
        .unwrap();
    assert!(
        asked.contains("background: `sleep 75`, `npm run dev`. If"),
        "{asked}"
    );
    assert!(asked.contains("give it in full again"), "{asked}");
    // Its message is no answer. If a usage limit or a dialog ends the turn now, the task stalls.
    let task = read(&app, &id).await;
    assert!(!task.status.is_terminal() && !paused(&task));
    let idle = idle_warning(&task, 0, task.updated_ms + WARN_MS).unwrap();
    assert!(idle.stalled && super::stalled(&task, None, true));
    // The server it leaves running does not hold the second Stop.
    assert_eq!(
        stop_codex(&app, &id, "finished-42", &["npm run dev"]).await,
        None
    );
    let task = read(&app, &id).await;
    assert_eq!(task.status, Status::Done);
    assert_eq!(task.note.as_deref(), Some("finished-42"));
}

#[tokio::test]
async fn each_turn_is_asked_about_its_commands_anew() {
    let (app, id) = setup(true).await;
    for turn in ["a", "b", "a"] {
        send(&app, &id, turn, "UserPromptSubmit", "").await;
        let asked = stop_codex_turn(&app, &id, turn, "one", &["make"]).await;
        let asked = asked.unwrap();
        assert!(asked.contains("`make`"), "{asked}");
        assert!(
            !asked.contains("last message"),
            "fields come with the finish command"
        );
    }
    // A prompt that steers the same turn does not renew it: this is the fields' reminder.
    send(&app, &id, "a", "UserPromptSubmit", "").await;
    let steered = stop_codex(&app, &id, "one", &["make"]).await.unwrap();
    assert!(!steered.contains("`make`"), "{steered}");
    // A late Stop of another turn neither asks nor answers.
    send(&app, &id, "b", "UserPromptSubmit", "").await;
    assert_eq!(stop_codex(&app, &id, "late", &["make"]).await, None);
    assert_eq!(turn(&app, &id).await.pending, None);
}

#[tokio::test]
async fn running_commands_and_missing_fields_each_have_their_own_attempt() {
    for commands_first in [true, false] {
        let (app, id) = setup(true).await;
        send(&app, &id, "a", "UserPromptSubmit", "").await;
        let mut order = [&["make"][..], &[]];
        if !commands_first {
            order.reverse();
        }
        for running in order {
            let reply = stop_codex(&app, &id, "text", running).await.unwrap();
            assert_eq!(reply.contains("`make`"), !running.is_empty(), "{reply}");
            assert_eq!(
                reply.contains("--field answer"),
                running.is_empty(),
                "{reply}"
            );
        }
        assert!(!read(&app, &id).await.status.is_terminal());
        assert_eq!(stop_codex(&app, &id, "text", &["make"]).await, None);
        assert_eq!(read(&app, &id).await.status, Status::Failed);
    }
}

#[tokio::test]
async fn replaying_a_lost_reply_repeats_the_question_about_commands() {
    let (app, id) = setup(true).await;
    send(&app, &id, "a", "UserPromptSubmit", "").await;
    let mut stop = WorkerTurnReq {
        task: id.clone(),
        event: "Stop".into(),
        turn: "a".into(),
        delivery: "first".into(),
        running: vec!["make".into()],
        ..Default::default()
    };
    let first = handle(&app, worker(), stop.clone()).await.unwrap();
    assert!(first.as_ref().unwrap().contains("`make`"));
    assert_eq!(handle(&app, worker(), stop.clone()).await.unwrap(), first);
    assert!(
        !turn(&app, &id).await.reminded,
        "the reminder is still unspent"
    );
    // The next Stop spends it, and a repeat of that one gives the reminder.
    stop.delivery = "second".into();
    let second = handle(&app, worker(), stop.clone()).await.unwrap();
    assert!(second.as_ref().unwrap().contains("--field answer"));
    assert_eq!(handle(&app, worker(), stop).await.unwrap(), second);
    assert!(!read(&app, &id).await.status.is_terminal());
}

#[tokio::test]
async fn a_long_list_of_commands_is_counted() {
    let (app, id) = setup(false).await;
    let task = read(&app, &id).await;
    let commands = vec!["make".to_owned(); MAX_COMMANDS + 2];
    let text = still_running(&task, &commands);
    assert_eq!(text.matches("`make`").count(), MAX_COMMANDS);
    assert!(text.contains(" and 2 more."), "{text}");
}

#[test]
fn a_provider_error_is_one_short_line() {
    assert_eq!(provider_error("", ""), "no details");
    assert_eq!(provider_error("rate_limit", ""), "rate_limit");
    assert_eq!(provider_error("", "a\tb"), "a b");
    let long = provider_error("unknown", &"🍐".repeat(MAX_ERROR));
    assert_eq!(long.chars().count(), MAX_ERROR + 1);
    assert!(long.ends_with('…'));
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
