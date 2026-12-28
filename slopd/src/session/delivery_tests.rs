use super::*;
use crate::application::launch::Launches;

#[test]
fn auto_resume_opens_picker_without_premature_confirmation() {
    let input = auto_resume_inputs();
    assert_eq!(input.len(), 3);
    assert!(matches!(
        &input[0],
        Input::Bytes(bytes) if bytes == b"/resume"
    ));
    assert!(matches!(&input[1], Input::Gap(_)));
    assert!(matches!(
        &input[2],
        Input::Keys { keys, literal: false } if keys == &["Enter"]
    ));
}

async fn delivery_fixture() -> (
    std::sync::Arc<SessionRuntime>,
    tokio::sync::mpsc::UnboundedReceiver<QueuedInput>,
) {
    delivery_fixture_config(Config::default()).await
}

async fn delivery_fixture_config(
    cfg: Config,
) -> (
    std::sync::Arc<SessionRuntime>,
    tokio::sync::mpsc::UnboundedReceiver<QueuedInput>,
) {
    let session = cfg
        .session("worker")
        .cloned()
        .unwrap_or_else(|| SessionCfg {
            name: "worker".into(),
            cmd: Some("test-agent".into()),
            ..Default::default()
        });
    let manager = crate::session::test_manager(cfg);
    let rx = install_agent_row(&manager, session, b"\x1b[?2004hready> ").await;
    (manager, rx)
}

/// A live agent row named "worker" whose screen shows `screen`, with its input queue.
async fn install_agent_row(
    manager: &std::sync::Arc<SessionRuntime>,
    session: SessionCfg,
    screen: &[u8],
) -> tokio::sync::mpsc::UnboundedReceiver<QueuedInput> {
    use crate::session::Live;
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let mut live = Live::new(session);
    live.role = SessionRole::Agent(AgentLifetime::Temporary);
    live.input.sender = Some(tx);
    manager.live.write().await.insert("worker".into(), live);
    let mut emu = crate::emu::SessionEmu::new(80, 24);
    emu.feed(screen);
    manager.apply_frame("worker", emu.render()).await;
    manager
        .live
        .write()
        .await
        .get_mut("worker")
        .unwrap()
        .capture
        .emu = Some(std::sync::Arc::new(std::sync::Mutex::new(emu)));
    rx
}

#[tokio::test]
async fn startup_recovery_leaves_this_daemons_own_records_to_their_delivery() {
    let socket = crate::test_support::TmuxSocket::new();
    let manager = crate::session::test_manager_with_socket(Config::default(), &socket.path);
    manager.tmux.spawn_sleeping("worker", "60").await.unwrap();
    let session = SessionCfg {
        name: "worker".into(),
        cmd: Some("test-agent".into()),
        ..Default::default()
    };
    // Autostart during reconciliation queues an initial prompt before recovery runs.
    let mut rx = install_agent_row(&manager, session, b"starting...").await;
    manager
        .queue_delivery("worker", "Initial prompt".into())
        .await;
    let recorded = async {
        loop {
            if let Some((buffer, _)) = manager.tmux.startup_input("worker").await.unwrap() {
                return buffer;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let buffer = tokio::time::timeout(Duration::from_secs(20), recorded)
        .await
        .unwrap();
    manager.resume_startup_input().await;
    // Pruning keeps the record its own delivery still owns.
    assert_eq!(
        manager
            .tmux
            .startup_input("worker")
            .await
            .unwrap()
            .map(|(buffer, _)| buffer),
        Some(buffer)
    );
    let emu = manager.live.read().await["worker"]
        .capture
        .emu
        .clone()
        .unwrap();
    let frame = {
        let mut emu = emu.lock().unwrap();
        emu.feed(b"\x1b[2J\x1b[H\x1b[?2004hready> ");
        emu.render()
    };
    manager.apply_frame("worker", frame).await;
    assert_prompt_submission(&mut rx, "Initial prompt").await;
    // A second delivery would settle on the same quiet screen and submit again.
    tokio::time::sleep(SETTLE_TIME + Duration::from_millis(500)).await;
    assert!(rx.try_recv().is_err(), "the prompt must be submitted once");
}

#[tokio::test]
async fn startup_input_pending_when_the_daemon_stops_is_delivered_after_restart() {
    let socket = crate::test_support::TmuxSocket::new();
    let worker = || SessionCfg {
        name: "worker".into(),
        cmd: Some("test-agent".into()),
        ..Default::default()
    };
    let before = crate::session::test_manager_with_socket(Config::default(), &socket.path);
    before.tmux.spawn_sleeping("worker", "60").await.unwrap();
    // The agent is still starting: no paste mode yet, so the prompt waits in a task.
    let mut lost = install_agent_row(&before, worker(), b"starting...").await;
    let prompt = "You are a SlopWorld worker. Run `slopctl task show`;";
    before.queue_delivery("worker", prompt.into()).await;
    let recorded = async {
        loop {
            if let Some((_, text)) = before.tmux.startup_input("worker").await.unwrap() {
                return text;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(20), recorded)
            .await
            .unwrap(),
        prompt
    );
    assert!(lost.try_recv().is_err());

    // A new daemon over the same tmux server adopts the pane, now at its composer.
    let after = crate::session::test_manager_with_socket(Config::default(), &socket.path);
    let mut rx = install_agent_row(&after, worker(), b"\x1b[?2004hready> ").await;
    after.resume_startup_input().await;
    assert_prompt_submission(&mut rx, prompt).await;
    let settled = async {
        while after.tmux.startup_input("worker").await.unwrap().is_some() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), settled)
        .await
        .unwrap();
    // A further restart has nothing left to replay.
    let again = crate::session::test_manager_with_socket(Config::default(), &socket.path);
    let mut rx = install_agent_row(&again, worker(), b"\x1b[?2004hready> ").await;
    again.resume_startup_input().await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(
        rx.try_recv().is_err(),
        "submitted input must not be replayed"
    );
}

async fn assert_prompt_submission(
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<QueuedInput>,
    expected: &str,
) {
    let paste = tokio::time::timeout(std::time::Duration::from_secs(20), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(paste.command, Input::Paste { bytes } if bytes == expected.as_bytes()));
    let delay = tokio::time::timeout(std::time::Duration::from_secs(20), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(delay.command, Input::Gap(duration) if duration == super::DELIVERY_ENTER_GAP));
    let enter = tokio::time::timeout(std::time::Duration::from_secs(20), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(enter.command, Input::Keys { keys, literal: false } if keys == ["Enter"]));
    assert!(rx.try_recv().is_err(), "delivery must submit exactly once");
}

#[tokio::test]
async fn worker_bootstrap_is_pasted_intact_then_submitted_once() {
    let (manager, mut rx) = delivery_fixture().await;
    let prompt = "Read the task and accept it.\nPreserve λ and literal {{ placeholders }}.";
    manager
        .deliver(&manager.delivery_target("worker").await.unwrap(), prompt)
        .await;
    assert_prompt_submission(&mut rx, prompt).await;
}

#[tokio::test]
async fn codex_startup_banner_with_paste_enabled_waits_for_the_composer() {
    let (manager, mut rx) = delivery_fixture().await;
    manager
        .live
        .write()
        .await
        .get_mut("worker")
        .unwrap()
        .cfg
        .cmd = Some("/usr/bin/codex --no-daemon".into());
    let target = manager.delivery_target("worker").await.unwrap();
    assert_eq!(target.ui, AgentUi::Codex);
    let emu = manager.live.read().await["worker"]
        .capture
        .emu
        .clone()
        .unwrap();
    let frame = {
        let mut emu = emu.lock().unwrap();
        emu.feed(b"\x1b[2J\x1b[HUpdate available!\r\nStarting...");
        emu.render()
    };
    manager.apply_frame("worker", frame).await;
    assert_eq!(
        manager
            .wait_ready_until(
                &target,
                tokio::time::Instant::now() + Duration::from_millis(850)
            )
            .await,
        Ready::Timeout
    );
    assert!(rx.try_recv().is_err());
    let frame = {
        let mut emu = emu.lock().unwrap();
        emu.feed("\x1b[2J\x1b[H› Ask Codex to do anything\r\x1b[3G".as_bytes());
        emu.render()
    };
    manager.apply_frame("worker", frame).await;
    manager.deliver(&target, "Read your task").await;
    assert_prompt_submission(&mut rx, "Read your task").await;
    // A dialog or hidden cursor between readiness and admission must defer input.
    for sequence in ["\r\nChoose an option", "\x1b[H\x1b[?25l"] {
        let frame = {
            let mut emu = emu.lock().unwrap();
            emu.feed(sequence.as_bytes());
            emu.render()
        };
        manager.apply_frame("worker", frame).await;
        assert_eq!(
            manager
                .admit_delivery(
                    &target,
                    DeliveryIntent::StartupPrompt("not ready"),
                    tokio::time::Instant::now() + READY_TIMEOUT
                )
                .await,
            Admission::Retry
        );
        assert!(rx.try_recv().is_err());
    }
}

#[tokio::test]
async fn claude_folder_trust_dialog_is_never_answered_by_startup_input() {
    let (manager, mut rx) = delivery_fixture().await;
    manager
        .live
        .write()
        .await
        .get_mut("worker")
        .unwrap()
        .cfg
        .cmd = Some("/usr/local/bin/claude --model opus".into());
    let target = manager.delivery_target("worker").await.unwrap();
    let emu = manager.live.read().await["worker"]
        .capture
        .emu
        .clone()
        .unwrap();
    // Claude 2.1 enables bracketed paste under its trust dialog, whose default is "No, exit".
    let frame = {
        let mut emu = emu.lock().unwrap();
        emu.feed(
            "\x1b[2J\x1b[H Accessing workspace:\r\n\r\n /tmp/slopworld/errand\r\n\r\n \
             Quick safety check: Is this a project you created or one you trust?\r\n\r\n \
             \u{276f} 1. Yes, I trust this folder\r\n   2. No, exit\r\n\r\n \
             Enter to confirm \u{b7} Esc to cancel"
                .as_bytes(),
        );
        emu.render()
    };
    manager.apply_frame("worker", frame).await;
    assert_eq!(
        manager
            .wait_ready_until(
                &target,
                tokio::time::Instant::now() + Duration::from_millis(1200)
            )
            .await,
        Ready::Timeout
    );
    assert!(rx.try_recv().is_err(), "the dialog must receive no input");
    // Once the dialog is answered, the composer receives the prompt.
    let frame = {
        let mut emu = emu.lock().unwrap();
        emu.feed("\x1b[2J\x1b[H\u{276f} \r\n  ? for shortcuts".as_bytes());
        emu.render()
    };
    manager.apply_frame("worker", frame).await;
    manager.deliver(&target, "Read your task").await;
    assert_prompt_submission(&mut rx, "Read your task").await;
}

/// A Claude agent "worker", idle for a turn, showing a permission prompt (SW-459).
async fn claude_on_permission_prompt() -> (
    std::sync::Arc<SessionRuntime>,
    tokio::sync::mpsc::UnboundedReceiver<QueuedInput>,
) {
    let session = SessionCfg {
        name: "worker".into(),
        cmd: Some("claude".into()),
        ..Default::default()
    };
    let manager = crate::session::test_manager(Config {
        sessions: vec![session.clone()],
        ..Default::default()
    });
    let rx = install_agent_row(
        &manager,
        session,
        "\x1b[?2004h\x1b[2J\x1b[H Edit file\r\n src/main.rs\r\n\r\n \
         Do you want to make this edit to main.rs?\r\n \u{276f} 1. Yes\r\n   \
         2. Yes, allow all edits during this session (shift+tab)\r\n   3. No\r\n\r\n \
         Esc to cancel \u{b7} Tab to amend"
            .as_bytes(),
    )
    .await;
    manager.live.write().await.get_mut("worker").unwrap().state = State::Idle;
    (manager, rx)
}

#[tokio::test]
async fn claude_permission_prompt_is_never_answered_by_a_followup() {
    let (manager, mut rx) = claude_on_permission_prompt().await;
    assert_eq!(
        manager.input_hold("worker").await,
        Some(DialogKind::Permission)
    );
    let identity = manager.session_cfg("worker").await.unwrap().state_id;
    let target = manager.delivery_target("worker").await.unwrap();
    let error = tokio::time::timeout(
        Duration::from_secs(20),
        manager.session_operation(manager.submit_followup(&target, "status?")),
    )
    .await
    .expect("commit waited for readiness under admission")
    .unwrap_err()
    .to_string();
    // The sender learns what holds the worker, not only that it was not ready (SW-569).
    assert!(error.contains("waiting on a permission prompt"), "{error}");
    assert!(rx.try_recv().is_err(), "the dialog must receive no input");
    assert_eq!(
        manager.input_hold_for_identity(&identity).await,
        Some(DialogKind::Permission)
    );
}

/// SW-573: admission saw the composer, then a permission prompt opened during the
/// paste/Enter gap. The consumer must hold the Enter, which would confirm "Yes".
#[tokio::test]
async fn followup_enter_is_held_when_a_dialog_opens_after_the_paste() {
    let (manager, _rx) = delivery_fixture().await;
    manager
        .live
        .write()
        .await
        .get_mut("worker")
        .unwrap()
        .cfg
        .cmd = Some("claude".into());
    let (sink, mut delivered) = tokio::sync::mpsc::unbounded_channel();
    *manager.input_sink.lock().unwrap() = Some(sink);
    let (identity, run) = {
        let live = manager.live.read().await;
        (live["worker"].cfg.state_id.clone(), live["worker"].run_id)
    };
    let target = manager.delivery_target("worker").await.unwrap();
    assert_eq!(target.ui, AgentUi::Claude);
    let emu = manager.live.read().await["worker"]
        .capture
        .emu
        .clone()
        .unwrap();
    let frame = {
        let mut emu = emu.lock().unwrap();
        emu.feed("\x1b[2J\x1b[H\u{276f} \r\n  ? for shortcuts".as_bytes());
        emu.render()
    };
    manager.apply_frame("worker", frame).await;
    // Unit tests have no tmux pane for follow-up admission, so this drives the consumer
    // directly: the paste already went through, and the Enter is queued behind the gap.
    let enter = QueuedInput::new(Input::AgentEnter {
        ui: AgentUi::Claude,
    });
    // 2. Within the gap the agent opens a permission prompt.
    let frame = {
        let mut emu = emu.lock().unwrap();
        emu.feed(
            "\x1b[2J\x1b[H Edit file\r\n src/main.rs\r\n\r\n \
             Do you want to make this edit to main.rs?\r\n \u{276f} 1. Yes\r\n   \
             2. Yes, allow all edits during this session (shift+tab)\r\n   3. No\r\n\r\n \
             Esc to cancel \u{b7} Tab to amend"
                .as_bytes(),
        );
        emu.render()
    };
    manager.apply_frame("worker", frame).await;
    // 3. The Enter is held; the queue stays alive for the run, and the hold is reported.
    assert!(
        manager
            .dispatch_queued_input("worker", &identity, run, enter)
            .await
    );
    assert!(delivered.try_recv().is_err(), "Enter answered the dialog");
    assert_eq!(
        manager.input_hold_for_identity(&identity).await,
        Some(DialogKind::Permission)
    );
    // Once answered, later Enters go through again.
    let frame = {
        let mut emu = emu.lock().unwrap();
        emu.feed("\x1b[2J\x1b[H\u{276f} status?\r\n  ? for shortcuts".as_bytes());
        emu.render()
    };
    manager.apply_frame("worker", frame).await;
    assert!(
        manager
            .dispatch_queued_input(
                "worker",
                &identity,
                run,
                QueuedInput::new(Input::AgentEnter {
                    ui: AgentUi::Claude
                }),
            )
            .await
    );
    assert!(matches!(
        delivered.try_recv().unwrap(),
        Input::AgentEnter { .. }
    ));
}

#[tokio::test]
async fn claude_transcript_quoting_the_trust_dialog_still_accepts_input() {
    let (manager, mut rx) = delivery_fixture().await;
    manager
        .live
        .write()
        .await
        .get_mut("worker")
        .unwrap()
        .cfg
        .cmd = Some("claude".into());
    let target = manager.delivery_target("worker").await.unwrap();
    let emu = manager.live.read().await["worker"]
        .capture
        .emu
        .clone()
        .unwrap();
    // An agent reading this code or its card shows the dialog's words above its composer.
    let frame = {
        let mut emu = emu.lock().unwrap();
        emu.feed(
            "\x1b[2J\x1b[H\u{25cf} Read delivery.rs:\r\n  \"Yes, I trust this folder\"\r\n  \
             \"Is this a project you created or one you trust\"\r\n  \
             Enter to confirm \u{b7} Esc to cancel\r\n\r\n\u{276f} \r\n  ? for shortcuts"
                .as_bytes(),
        );
        emu.render()
    };
    manager.apply_frame("worker", frame).await;
    manager.deliver(&target, "Next step").await;
    assert_prompt_submission(&mut rx, "Next step").await;
}

#[tokio::test]
async fn errand_delivers_text_verbatim_before_submission() {
    let (manager, mut rx) = delivery_fixture().await;
    Launches::new(&crate::application::Application::from_runtime(&manager))
        .queue_errand_delivery(
            "worker",
            &LaunchContent {
                text: "First context\n{{ agent }}".into(),
                ..Default::default()
            },
        )
        .await;
    assert_prompt_submission(&mut rx, "First context\n{{ agent }}").await;
}

#[tokio::test]
async fn stopped_or_missing_session_receives_no_prompt_or_enter() {
    let (manager, mut rx) = delivery_fixture().await;
    manager.live.write().await.get_mut("worker").unwrap().state = crate::session::State::Down;
    manager
        .deliver(
            &manager.delivery_target("worker").await.unwrap(),
            "do not submit",
        )
        .await;
    manager
        .queue_delivery("missing", "do not submit".into())
        .await;
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn queued_prompts_are_never_typed_into_a_shell() {
    // A worker or errand prompt pasted into a shell runs its backticked commands (SW-460).
    for cmd in ["bash", "bash -l", "/bin/zsh -i"] {
        let (manager, mut rx) = delivery_fixture().await;
        {
            let mut live = manager.live.write().await;
            let worker = live.get_mut("worker").unwrap();
            worker.cfg.cmd = Some(cmd.into());
            worker.state = State::Idle;
        }
        let target = manager.delivery_target("worker").await.unwrap();
        assert!(!target.requires_paste_mode, "{cmd}");
        manager
            .queue_delivery("worker", "run `slopctl task finish`".into())
            .await;
        assert!(rx.try_recv().is_err(), "{cmd}");
    }
    // An agent app keeps paste mode.
    let (manager, _rx) = delivery_fixture().await;
    let target = manager.delivery_target("worker").await.unwrap();
    assert!(target.requires_paste_mode);
}

#[tokio::test]
async fn delayed_prompts_reject_restart_and_replacement_during_readiness() {
    for replace_identity in [false, true] {
        let (manager, mut rx) = delivery_fixture().await;
        let target = manager.delivery_target("worker").await.unwrap();
        let mut delivery = Box::pin(manager.deliver(&target, "stale"));
        assert!(futures::poll!(delivery.as_mut()).is_pending());
        {
            let mut live = manager.live.write().await;
            let current = live.get_mut("worker").unwrap();
            if replace_identity {
                current.cfg.state_id = crate::storage_id::draft_identity();
            } else {
                current.run_id += 1;
            }
        }
        tokio::time::timeout(Duration::from_secs(20), delivery)
            .await
            .unwrap();
        assert!(rx.try_recv().is_err());
    }
}

#[tokio::test]
async fn every_delivery_intent_rechecks_ownership_after_waiting_for_admission() {
    for intent in [
        DeliveryIntent::StartupPrompt("stale"),
        DeliveryIntent::Followup("stale"),
        DeliveryIntent::AutoResume,
        DeliveryIntent::ResumeSelection(0),
    ] {
        let (manager, mut rx) = delivery_fixture().await;
        let target = manager.delivery_target("worker").await.unwrap();
        let guard = manager.session_boundary.write().await;
        let mut admission = Box::pin(manager.admit_delivery(
            &target,
            intent,
            tokio::time::Instant::now() + super::READY_TIMEOUT,
        ));
        assert!(futures::poll!(admission.as_mut()).is_pending());
        {
            let mut live = manager.live.write().await;
            let current = live.get_mut("worker").unwrap();
            current.run_id += 1;
            current.input.auto_resume_pending = true;
        }
        drop(guard);
        admission.await;
        manager.finish_auto_resume(&target).await;
        assert!(rx.try_recv().is_err());
        assert!(
            manager.live.read().await["worker"]
                .input
                .auto_resume_pending
        );
    }
}

#[tokio::test]
async fn stable_startup_text_without_paste_mode_is_not_submitted_on_timeout() {
    let (manager, mut rx) = delivery_fixture().await;
    let emu = manager.live.read().await["worker"]
        .capture
        .emu
        .clone()
        .unwrap();
    emu.lock().unwrap().feed(b"\x1b[?2004l");
    let target = manager.delivery_target("worker").await.unwrap();
    manager
        .deliver_until(
            &target,
            "unsafe startup input",
            tokio::time::Instant::now() + Duration::from_millis(850),
        )
        .await;
    assert!(rx.try_recv().is_err());
    // A mode-only handshake must begin a new settling period even if seq is unchanged.
    emu.lock().unwrap().feed(b"\x1b[?2004h");
    manager.deliver(&target, "ready input").await;
    assert_prompt_submission(&mut rx, "ready input").await;
}

#[tokio::test]
async fn paste_mode_is_rechecked_when_startup_input_is_admitted() {
    let (manager, mut rx) = delivery_fixture().await;
    let target = manager.delivery_target("worker").await.unwrap();
    manager.live.read().await["worker"]
        .capture
        .emu
        .as_ref()
        .unwrap()
        .lock()
        .unwrap()
        .feed(b"\x1b[?2004l");
    manager
        .admit_delivery(
            &target,
            DeliveryIntent::StartupPrompt("no longer ready"),
            tokio::time::Instant::now() + super::READY_TIMEOUT,
        )
        .await;
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn host_shell_delivery_does_not_require_agent_paste_mode() {
    let (manager, mut rx) = delivery_fixture().await;
    manager.live.write().await.get_mut("worker").unwrap().role = SessionRole::HostAction;
    manager.live.read().await["worker"]
        .capture
        .emu
        .as_ref()
        .unwrap()
        .lock()
        .unwrap()
        .feed(b"\x1b[?2004l");
    manager
        .deliver(
            &manager.delivery_target("worker").await.unwrap(),
            "shell input",
        )
        .await;
    assert_prompt_submission(&mut rx, "shell input").await;
}

#[tokio::test]
async fn attached_startup_reader_waits_for_a_frame_instead_of_abandoning_delivery() {
    let (manager, _rx) = delivery_fixture().await;
    {
        let mut live = manager.live.write().await;
        let current = live.get_mut("worker").unwrap();
        current.state = crate::session::State::Down;
        current.screen = None;
        current.capture.reader_token = Some(std::sync::Arc::new(()));
    }
    let target = manager.delivery_target("worker").await.unwrap();
    assert!(matches!(
        manager
            .wait_ready_until(&target, tokio::time::Instant::now())
            .await,
        super::Ready::Timeout
    ));
}

#[tokio::test]
async fn readiness_timeout_fails_only_the_undelivered_workers_current_task() {
    let (manager, mut rx) = delivery_fixture().await;
    let identity = manager.live.read().await["worker"].cfg.state_id.clone();
    let task = manager
        .create_task_owned(
            crate::tasks::Participant {
                name: crate::tasks::HOST.into(),
                identity: crate::tasks::HOST.into(),
            },
            crate::tasks::Participant {
                name: "worker".into(),
                identity,
            },
            "review".into(),
            Some(crate::tasks::WorkerTask {
                session: "worker".into(),
                parent: crate::tasks::HOST.into(),
                durable: true,
            }),
        )
        .await
        .unwrap();
    {
        let mut live = manager.live.write().await;
        let current = live.get_mut("worker").unwrap();
        current.cfg.worker = true;
        current.cfg.task_id = task.id.clone();
    }
    let target = manager.delivery_target("worker").await.unwrap();
    manager
        .deliver_until(&target, "never delivered", tokio::time::Instant::now())
        .await;
    assert!(rx.try_recv().is_err());
    assert_eq!(
        manager
            .task_store()
            .task_for_async(crate::tasks::HOST, &task.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        crate::tasks::Status::Failed
    );
}

#[tokio::test]
async fn delivery_retries_readiness_lost_while_waiting_for_admission() {
    for recover in [true, false] {
        let (manager, mut rx) = delivery_fixture().await;
        let target = manager.delivery_target("worker").await.unwrap();
        let deadline =
            tokio::time::Instant::now() + Duration::from_secs(if recover { 60 } else { 6 });
        let guard = manager.session_boundary.write().await;
        let mut delivery = Box::pin(manager.submit_when_ready(
            &target,
            DeliveryIntent::StartupPrompt("retry prompt"),
            deadline,
        ));
        // Polling explicitly keeps delivery suspended until the screen has settled;
        // the next poll reaches admission and blocks on the boundary we own.
        assert!(futures::poll!(delivery.as_mut()).is_pending());
        tokio::time::sleep(super::SETTLE_TIME + Duration::from_millis(10)).await;
        assert!(futures::poll!(delivery.as_mut()).is_pending());
        let emu = manager.live.read().await["worker"]
            .capture
            .emu
            .clone()
            .unwrap();
        emu.lock().unwrap().feed(b"\x1b[?2004l");
        drop(guard);
        // Admission must reject the changed mode and return to readiness waiting.
        assert!(futures::poll!(delivery.as_mut()).is_pending());
        assert!(rx.try_recv().is_err());
        if recover {
            emu.lock().unwrap().feed(b"\x1b[?2004h");
            assert!(matches!(delivery.await, super::Ready::Settled(_)));
            assert_prompt_submission(&mut rx, "retry prompt").await;
        } else {
            assert!(matches!(delivery.await, super::Ready::Timeout));
            assert!(rx.try_recv().is_err());
        }
    }
}

#[tokio::test]
async fn admission_does_not_submit_after_its_deadline() {
    let (manager, mut rx) = delivery_fixture().await;
    let target = manager.delivery_target("worker").await.unwrap();
    let guard = manager.session_boundary.write().await;
    let mut admission = Box::pin(manager.admit_delivery(
        &target,
        DeliveryIntent::StartupPrompt("expired"),
        tokio::time::Instant::now(),
    ));
    assert!(futures::poll!(admission.as_mut()).is_pending());
    drop(guard);
    assert_eq!(admission.await, super::Admission::Timeout);
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn queued_auto_resume_submits_current_run_and_publishes_completion() {
    let (manager, mut rx) = delivery_fixture().await;
    let run_id = {
        let mut rows = manager.live.write().await;
        let row = rows.get_mut("worker").unwrap();
        row.input.auto_resume_pending = true;
        row.run_id
    };
    let mut events = manager.application.subscribe();
    manager.queue_auto_resume("missing", run_id).await;
    manager.queue_auto_resume("worker", run_id + 1).await;
    assert!(rx.try_recv().is_err());
    assert!(
        manager.live.read().await["worker"]
            .input
            .auto_resume_pending
    );
    manager.queue_auto_resume("worker", run_id).await;
    let capture = manager.clone();
    let consumer = tokio::spawn(async move {
        let mut actual = Vec::new();
        let mut opened = None;
        while let Some(input) = rx.recv().await {
            if let Input::Fence(done) = input.command {
                if opened.is_some() {
                    let mut emu = crate::emu::SessionEmu::new(80, 24);
                    emu.feed(b"restored conversation> ");
                    capture.apply_frame("worker", emu.render()).await;
                    done.send(()).unwrap();
                    break;
                }
                done.send(()).unwrap();
                // Loading takes longer than the old fixed Enter gap. No confirmation
                // may be queued until a new picker frame has appeared and settled.
                tokio::time::sleep(ENTER_GAP * 2).await;
                assert!(rx.try_recv().is_err());
                let mut emu = crate::emu::SessionEmu::new(80, 24);
                emu.feed(b"Resume session: saved conversation");
                opened = Some(tokio::time::Instant::now());
                capture.apply_frame("worker", emu.render()).await;
            } else {
                assert!(
                    opened.is_none_or(|opened| opened.elapsed() >= SETTLE_TIME),
                    "picker must settle before Enter"
                );
                actual.push(input);
            }
        }
        actual
    });
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if matches!(events.recv().await.unwrap().event(), Event::Sessions { .. }) {
                break;
            }
        }
    })
    .await
    .unwrap();
    assert!(
        !manager.live.read().await["worker"]
            .input
            .auto_resume_pending
    );
    let actual = consumer.await.unwrap();
    assert_eq!(actual.len(), 4);
    assert!(matches!(&actual[0].command, Input::Bytes(bytes) if bytes == b"/resume"));
    assert!(matches!(&actual[1].command, Input::Gap(gap) if *gap == ENTER_GAP));
    for index in [2, 3] {
        assert!(
            matches!(&actual[index].command, Input::Keys { keys, literal: false } if keys == &["Enter"])
        );
    }
}

#[tokio::test]
async fn followups_reject_shell_templates_hosts_and_control_sequences_before_queueing() {
    let (manager, mut rx) = delivery_fixture().await;
    {
        let mut live = manager.live.write().await;
        let worker = live.get_mut("worker").unwrap();
        worker.cfg.worker = true;
        worker.state = State::Idle;
        // An explicit command line wins over the preset; clear it so `bash` runs.
        worker.cfg.cmd = None;
        worker.cfg.command = "bash".into();
    }
    let error = manager
        .followup_delivery("worker", "hello\nrm -rf fake")
        .await
        .unwrap_err();
    // `bash` resolves to a shell executable, so the shell-worker check refuses first.
    assert!(error.to_string().contains("shell workers"), "{error}");
    {
        let mut live = manager.live.write().await;
        let worker = live.get_mut("worker").unwrap();
        worker.cfg.command.clear();
        worker.cfg.cmd = Some("/bin/bash".into());
    }
    assert!(
        manager
            .followup_delivery("worker", "hello")
            .await
            .unwrap_err()
            .to_string()
            .contains("shell workers")
    );
    assert!(
        manager
            .followup_delivery("worker", "\u{1b}[200~")
            .await
            .unwrap_err()
            .to_string()
            .contains("control")
    );
    manager.live.write().await.get_mut("worker").unwrap().state = State::Down;
    assert!(
        manager
            .followup_delivery("worker", "hello")
            .await
            .unwrap_err()
            .to_string()
            .contains("live agent")
    );
    {
        let mut live = manager.live.write().await;
        let worker = live.get_mut("worker").unwrap();
        worker.state = State::Idle;
        worker.role = SessionRole::HostShell;
    }
    assert!(
        manager
            .followup_delivery("worker", "hello")
            .await
            .unwrap_err()
            .to_string()
            .contains("live agent")
    );
    assert!(rx.try_recv().is_err());
}

async fn task_worker_delivery_fixture() -> (
    std::sync::Arc<SessionRuntime>,
    tokio::sync::mpsc::UnboundedReceiver<QueuedInput>,
    crate::tasks::Task,
) {
    let (manager, rx) = delivery_fixture_config(Config {
        sessions: vec![SessionCfg {
            name: "worker".into(),
            cmd: Some("test-agent".into()),
            worker: true,
            ..Default::default()
        }],
        ..Default::default()
    })
    .await;
    let sender = manager.task_participant(crate::tasks::HOST).await.unwrap();
    let recipient = manager.task_participant("worker").await.unwrap();
    let task = manager
        .create_task_owned(
            sender,
            recipient,
            "Initial work".into(),
            Some(crate::tasks::WorkerTask {
                session: "worker".into(),
                parent: crate::tasks::HOST.into(),
                durable: true,
            }),
        )
        .await
        .unwrap();
    // The launch task is the saved one: it is what the worker's SLOPWORLD_TASK_ID names.
    manager
        .configuration()
        .update_cfg(crate::config::transactions::ConfigMutation::Agents, |cfg| {
            cfg.sessions
                .iter_mut()
                .find(|session| session.name == "worker")
                .ok_or_else(|| anyhow::anyhow!("worker is missing"))?
                .task_id = task.id.clone();
            Ok(())
        })
        .await
        .unwrap();
    manager
        .live
        .write()
        .await
        .get_mut("worker")
        .unwrap()
        .cfg
        .task_id = task.id.clone();
    {
        let mut live = manager.live.write().await;
        let worker = live.get_mut("worker").unwrap();
        worker.cfg.worker = true;
        worker.state = State::Idle;
    }
    (manager, rx, task)
}

#[tokio::test]
async fn worker_followup_delivers_verbatim_without_changing_task_history() {
    Box::pin(assert_followup_delivery(true)).await;
}

#[tokio::test]
async fn project_agent_followup_delivers_verbatim_without_changing_task_history() {
    Box::pin(assert_followup_delivery(false)).await;
}

async fn project_agent_delivery_fixture() -> (
    std::sync::Arc<SessionRuntime>,
    tokio::sync::mpsc::UnboundedReceiver<QueuedInput>,
    crate::tasks::Task,
) {
    let (manager, rx) = delivery_fixture_config(Config {
        sessions: vec![
            SessionCfg {
                name: "sender".into(),
                project: "repo".into(),
                permissions: serde_json::from_value(serde_json::json!({
                    "followup": "project_agents"
                }))
                .unwrap(),
                ..Default::default()
            },
            SessionCfg {
                name: "worker".into(),
                project: "repo".into(),
                cmd: Some("test-agent".into()),
                ..Default::default()
            },
        ],
        ..Default::default()
    })
    .await;
    let sender = manager.task_participant("sender").await.unwrap();
    let recipient = manager.task_participant("worker").await.unwrap();
    let task = manager
        .create_task_owned(sender, recipient, "Initial work".into(), None)
        .await
        .unwrap();
    assert!(task.worker.is_none());
    manager.live.write().await.get_mut("worker").unwrap().state = State::Idle;
    (manager, rx, task)
}

async fn spawn_followup_receiver(manager: &SessionRuntime) {
    let root = manager.cfg_path().parent().unwrap();
    let script = r#"import os, pathlib, tty
root = pathlib.Path('.')
tty.setraw(0)
os.write(1, b'\x1b[?2004hready> ')
(root / 'followup-ready').write_text('ready')
data = bytearray()
while not data.endswith(b'\r'):
    data.extend(os.read(0, 65536))
# File existence signals completion to the test, so publish only after closing.
pending = root / 'followup-received.tmp'
pending.write_bytes(data)
pending.rename(root / 'followup-received')
import time
time.sleep(60)
"#;
    manager
        .tmux
        .spawn(
            "worker",
            root.to_str().unwrap(),
            80,
            24,
            &["python3".into(), "-c".into(), script.into()],
            false,
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(20), async {
        while !root.join("followup-ready").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

async fn assert_followup_delivery(worker: bool) {
    let (manager, mut rx, task) = if worker {
        task_worker_delivery_fixture().await
    } else {
        project_agent_delivery_fixture().await
    };
    let sender = if worker { crate::tasks::HOST } else { "sender" };
    let cap = if worker {
        crate::credentials::Cap::Root
    } else {
        crate::credentials::Cap::scoped(sender)
    };
    let app = crate::application::Application::from_runtime(&manager);
    let root = manager.cfg_path().parent().unwrap();
    spawn_followup_receiver(&manager).await;
    crate::application::worker_tasks::followup(
        &app,
        &cap,
        Some(app.config_authority.root_generation()),
        Some(sender.into()),
        task.id.clone(),
        "Check the tests λ".into(),
    )
    .await
    .unwrap();
    let tasks = manager.task_store().all_tasks_async().await.unwrap();
    assert_eq!(tasks[0].status, task.status);
    assert_eq!(tasks[0].note, task.note);
    assert_eq!(tasks[0].history, task.history);
    let paste = rx.recv().await.unwrap();
    assert!(
        matches!(&paste.command, Input::AgentPaste { bytes } if String::from_utf8_lossy(bytes).contains("Check the tests λ"))
    );
    SessionRuntime::send_input(&manager.tmux, "worker", paste).await;
    let gap = rx.recv().await.unwrap();
    assert!(matches!(&gap.command, Input::Gap(_)));
    SessionRuntime::send_input(&manager.tmux, "worker", gap).await;
    let enter = rx.recv().await.unwrap();
    assert!(matches!(&enter.command, Input::AgentEnter { .. }));
    SessionRuntime::send_input(&manager.tmux, "worker", enter).await;
    tokio::time::timeout(Duration::from_secs(20), async {
        while !root.join("followup-received").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let received = std::fs::read(root.join("followup-received")).unwrap();
    // A worker's own launch task goes verbatim; a project agent has no launch task, so the
    // message names the task it is about (SW-455).
    let text = if worker {
        "Check the tests λ".to_owned()
    } else {
        crate::application::worker_tasks::other_task_followup_text("Check the tests λ", &task.id)
    };
    assert!(text.contains(&task.id) != worker, "{text}");
    let expected = format!("\u{1b}[200~{text}\u{1b}[201~\r");
    assert_eq!(String::from_utf8_lossy(&received), expected);
    assert!(rx.try_recv().is_err());
}

/// The worker finished and its checks run; the sender sends more work.
#[tokio::test]
async fn a_followup_to_a_checking_task_reopens_it() {
    use crate::tasks::{Gate, Status};
    let (manager, mut rx, task) = task_worker_delivery_fixture().await;
    spawn_followup_receiver(&manager).await;
    let (who, id) = (task.to_id.clone(), task.id.clone());
    manager
        .task_store()
        .run(move |tasks| {
            let gate = Some(Gate {
                round: "round-1".into(),
                finish_note: "Built it.".into(),
                ..Default::default()
            });
            tasks.update_gated(&who, "worker", &id, Status::Checking, None, gate, None)?;
            tasks.set_gate_runs(&id, vec!["run-1".into()])
        })
        .await
        .unwrap();
    let app = crate::application::Application::from_runtime(&manager);
    crate::application::worker_tasks::followup(
        &app,
        &crate::credentials::Cap::Root,
        Some(app.config_authority.root_generation()),
        Some(crate::tasks::HOST.into()),
        task.id.clone(),
        "Also update the docs".into(),
    )
    .await
    .unwrap();
    let reopened = manager.task_store().task_any_async(&task.id).await.unwrap();
    let reopened = reopened.unwrap();
    assert_eq!(reopened.status, Status::Queued);
    assert!(reopened.gate.unwrap().runs.is_empty());
    let text =
        crate::application::worker_tasks::reopened_followup_text("Also update the docs", &task.id);
    let paste = rx.recv().await.unwrap();
    assert!(
        matches!(&paste.command, Input::AgentPaste { bytes } if *bytes == text.as_bytes()),
        "the worker is told to finish the task again"
    );
}

#[tokio::test]
async fn a_failed_round_an_earlier_daemon_left_reaches_the_worker_once() {
    let (manager, mut rx, task) = task_worker_delivery_fixture().await;
    spawn_followup_receiver(&manager).await;
    let id = task.id.clone();
    manager
        .task_store()
        .run(move |tasks| {
            let gate = crate::tasks::Gate {
                attempts: 1,
                hand_back: "Checks failed: fix them.".into(),
                ..Default::default()
            };
            tasks.update_gated(
                &task.to_id,
                "worker",
                &task.id,
                crate::tasks::Status::Working,
                None,
                Some(gate),
                None,
            )
        })
        .await
        .unwrap();
    let app = crate::application::Application::from_runtime(&manager);
    crate::application::finish_gate::FinishGates::new(&app)
        .rearm()
        .await;
    for index in 0..3 {
        let input = tokio::time::timeout(Duration::from_secs(30), rx.recv())
            .await
            .unwrap()
            .unwrap();
        if index == 0 {
            assert!(
                matches!(&input.command, Input::AgentPaste { bytes } if String::from_utf8_lossy(bytes).contains("Checks failed: fix them."))
            );
        }
        SessionRuntime::send_input(&manager.tmux, "worker", input).await;
    }
    let mut task = manager
        .task_store()
        .task_any_async(&id)
        .await
        .unwrap()
        .unwrap();
    for _ in 0..1_200 {
        if task.gate.as_ref().unwrap().hand_back.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        task = manager
            .task_store()
            .task_any_async(&id)
            .await
            .unwrap()
            .unwrap();
    }
    assert_eq!(task.status, crate::tasks::Status::Working);
    assert_eq!(task.gate.unwrap().hand_back, "");
}

/// A failure waits until its worker is ready; what the task became meanwhile decides.
#[tokio::test]
async fn a_failed_round_whose_task_moved_on_while_it_waited_is_not_sent() {
    use crate::tasks::{Gate, Status};
    for next in [Status::Canceled, Status::Checking] {
        let (manager, mut rx, task) = task_worker_delivery_fixture().await;
        spawn_followup_receiver(&manager).await;
        let app = crate::application::Application::from_runtime(&manager);
        let update = async |status: Status, gate: Gate| {
            let (who, id) = (task.to_id.clone(), task.id.clone());
            let gate = Some(gate);
            let updated = manager.task_store().run(move |tasks| {
                tasks.update_gated(&who, "worker", &id, status, None, gate, None)
            });
            updated.await.unwrap()
        };
        let failed = Gate {
            round: "round-1".into(),
            attempts: 1,
            hand_back: "Checks failed: fix them.".into(),
            ..Default::default()
        };
        let owed = update(Status::Working, failed).await;
        let screen = {
            let mut live = manager.live.write().await;
            live.get_mut("worker").unwrap().screen.take()
        };
        let delivery = crate::application::finish_gate::deliver_failure(&app, &owed);
        tokio::pin!(delivery);
        let waited = tokio::time::timeout(Duration::from_millis(300), delivery.as_mut()).await;
        assert!(waited.is_err(), "the worker is not ready");
        if next == Status::Canceled {
            let ids = std::slice::from_ref(&task.id);
            let canceled = manager
                .task_store()
                .cancel_tasks_async("host", "host", ids, true);
            assert_eq!(canceled.await.unwrap().committed, ids);
        } else {
            let again = Gate {
                round: "round-2".into(),
                attempts: 1,
                ..Default::default()
            };
            update(next, again).await;
        }
        let moved_on = manager.task_store().task_any_async(&task.id).await.unwrap();
        manager.live.write().await.get_mut("worker").unwrap().screen = screen;
        tokio::time::timeout(Duration::from_secs(30), delivery)
            .await
            .unwrap();
        assert!(rx.try_recv().is_err(), "{next:?}: the old failure was sent");
        let after = manager.task_store().task_any_async(&task.id).await.unwrap();
        let state = |task: Option<crate::tasks::Task>| {
            let task = task.unwrap();
            (task.status, task.note, task.gate.unwrap().round)
        };
        assert_eq!(state(after), state(moved_on));
    }
}

/// The worker is at work on another task (or a dialog is open) for longer than one
/// readiness wait: it is alive, so its failure waits for it.
#[tokio::test]
async fn a_failed_round_waits_for_a_busy_worker() {
    use crate::tasks::{Gate, Status};
    let (manager, mut rx, task) = task_worker_delivery_fixture().await;
    spawn_followup_receiver(&manager).await;
    let app = crate::application::Application::from_runtime(&manager);
    let (who, id) = (task.to_id.clone(), task.id.clone());
    let owed = manager
        .task_store()
        .run(move |tasks| {
            let gate = Some(Gate {
                round: "round-1".into(),
                attempts: 1,
                hand_back: "Checks failed: fix them.".into(),
                ..Default::default()
            });
            tasks.update_gated(&who, "worker", &id, Status::Working, None, gate, None)
        })
        .await
        .unwrap();
    let screen = {
        let mut live = manager.live.write().await;
        live.get_mut("worker").unwrap().screen.take()
    };
    let delivery = crate::application::finish_gate::deliver_failure(&app, &owed);
    tokio::pin!(delivery);
    let waited = tokio::time::timeout(Duration::from_millis(300), delivery.as_mut()).await;
    assert!(waited.is_err(), "the worker is not ready");
    // One readiness wait passes. Only the jump is on the paused clock: the store and tmux
    // answer in real time.
    tokio::time::pause();
    tokio::time::advance(READY_TIMEOUT + Duration::from_secs(1)).await;
    tokio::time::resume();
    let waited = tokio::time::timeout(Duration::from_secs(1), delivery.as_mut()).await;
    assert!(waited.is_err(), "the failure waits on");
    let current = manager.task_store().task_any_async(&task.id).await.unwrap();
    let current = current.unwrap();
    assert_eq!(current.status, Status::Working, "{:?}", current.note);
    assert!(current.owes_hand_back("round-1"));

    manager.live.write().await.get_mut("worker").unwrap().screen = screen;
    tokio::time::timeout(Duration::from_secs(30), delivery)
        .await
        .unwrap();
    let paste = rx.recv().await.unwrap();
    assert!(
        matches!(&paste.command, Input::AgentPaste { bytes } if bytes == b"Checks failed: fix them.")
    );
    let told = manager.task_store().task_any_async(&task.id).await.unwrap();
    let told = told.unwrap();
    assert_eq!(told.status, Status::Working);
    assert_eq!(told.gate.unwrap().hand_back, "");
}

#[tokio::test]
async fn followup_wait_allows_lifecycle_and_rejects_a_replaced_run() {
    let (manager, mut rx) = delivery_fixture().await;
    let target = manager.delivery_target("worker").await.unwrap();
    manager.live.write().await.get_mut("worker").unwrap().screen = None;
    let waiting = manager.wait_followup(&target);
    tokio::pin!(waiting);
    assert!(futures::poll!(waiting.as_mut()).is_pending());
    tokio::time::timeout(
        Duration::from_secs(20),
        manager.session_operation(async {
            manager.live.write().await.get_mut("worker").unwrap().run_id += 1;
        }),
    )
    .await
    .expect("readiness wait blocked lifecycle");
    assert!(waiting.await.unwrap_err().to_string().contains("restarted"));
    assert!(manager.submit_followup(&target, "stale").await.is_err());
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn followup_commit_does_not_wait_when_readiness_is_lost() {
    let (manager, mut rx) = delivery_fixture().await;
    let mut target = manager.delivery_target("worker").await.unwrap();
    target.ui = AgentUi::Codex;
    let result = tokio::time::timeout(
        Duration::from_secs(20),
        manager.session_operation(manager.submit_followup(&target, "retry later")),
    )
    .await
    .expect("commit waited for readiness under admission");
    assert!(result.unwrap_err().to_string().contains("not ready"));
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn initial_library_prompt_waits_until_prior_queue_input_is_consumed() {
    let (manager, mut rx) = delivery_fixture_config(Config {
        sessions: vec![SessionCfg {
            name: "worker".into(),
            project: "repo".into(),
            cmd: Some("test-agent".into()),
            initial_prompt: "Startup instructions".into(),
            ..Default::default()
        }],
        projects: vec![crate::config::ProjectCfg::at(
            "repo",
            "/resolved/{{ agent }}",
        )],
        library: vec![
            crate::config::LibraryItemCfg::named("Startup instructions")
                .with_text("{{ agent }}|{{ project }}|{{ directory }}|{{ command }}"),
        ],
        ..Default::default()
    })
    .await;
    let target = manager.delivery_target("worker").await.unwrap();
    let pending = {
        let manager = manager.clone();
        tokio::spawn(async move {
            manager
                .deliver_initial(&target, tokio::time::Instant::now() + READY_TIMEOUT)
                .await;
        })
    };
    let Input::Fence(done) = rx.recv().await.unwrap().command else {
        panic!("initial delivery must first wait for the queue");
    };
    assert!(rx.try_recv().is_err());
    done.send(()).unwrap();
    assert_prompt_submission(&mut rx, "worker|repo|/resolved/{{ agent }}|test-agent").await;
    pending.await.unwrap();
}

#[tokio::test]
async fn initial_library_prompt_gets_a_floor_after_resume_spends_the_startup_deadline() {
    let (manager, mut rx) = delivery_fixture_config(Config {
        sessions: vec![SessionCfg {
            name: "worker".into(),
            project: "repo".into(),
            cmd: Some("test-agent".into()),
            initial_prompt: "Startup".into(),
            ..Default::default()
        }],
        projects: vec![crate::config::ProjectCfg::at("repo", "/repo")],
        library: vec![crate::config::LibraryItemCfg::named("Startup").with_text("Read the task")],
        ..Default::default()
    })
    .await;
    let target = manager.delivery_target("worker").await.unwrap();
    let spent = tokio::time::Instant::now();
    let pending = {
        let manager = manager.clone();
        tokio::spawn(async move { manager.deliver_initial(&target, spent).await })
    };
    let Input::Fence(done) = rx.recv().await.unwrap().command else {
        panic!("initial delivery must first wait for the queue");
    };
    // Drain the queue after the spent deadline but inside the floor.
    tokio::time::sleep(Duration::from_millis(100)).await;
    done.send(()).expect("the fence must still be waiting");
    assert_prompt_submission(&mut rx, "Read the task").await;
    pending.await.unwrap();
}

#[tokio::test]
async fn stalled_resume_dismisses_picker_and_releases_input_before_deadline() {
    let (manager, mut rx) = delivery_fixture().await;
    manager
        .live
        .write()
        .await
        .get_mut("worker")
        .unwrap()
        .input
        .auto_resume_pending = true;
    let target = manager.delivery_target("worker").await.unwrap();
    let producer = manager.clone();
    let task = tokio::spawn(async move {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
        let resuming = Box::pin(producer.resume_until(&target, deadline));
        producer.release_input_after(&target, resuming).await;
    });
    loop {
        let input = tokio::time::timeout(Duration::from_secs(20), rx.recv())
            .await
            .unwrap()
            .unwrap();
        if let Input::Fence(done) = input.command {
            // The picker consumed input but never returned to an input-ready composer.
            manager.live.read().await["worker"]
                .capture
                .emu
                .as_ref()
                .unwrap()
                .lock()
                .unwrap()
                .feed(b"\x1b[?2004l");
            done.send(()).unwrap();
            break;
        }
    }
    tokio::time::timeout(Duration::from_secs(20), task)
        .await
        .unwrap()
        .unwrap();
    assert!(
        !manager.live.read().await["worker"]
            .input
            .auto_resume_pending
    );
    let input = rx.try_recv().unwrap();
    assert!(matches!(input.command, Input::Keys { keys, literal: false } if keys == ["Escape"]));
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn resume_confirmation_rechecks_the_settled_frame_after_admission_wait() {
    let (manager, mut rx) = delivery_fixture().await;
    let target = manager.delivery_target("worker").await.unwrap();
    let seq = manager.live.read().await["worker"].seq;
    let guard = manager.session_boundary.write().await;
    let mut admission = Box::pin(manager.admit_settled_delivery(
        &target,
        DeliveryIntent::ResumeSelection(0),
        tokio::time::Instant::now() + READY_TIMEOUT,
        Some(seq),
    ));
    assert!(futures::poll!(admission.as_mut()).is_pending());
    manager.live.write().await.get_mut("worker").unwrap().seq += 1;
    drop(guard);
    assert_eq!(admission.await, Admission::Retry);
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn resume_without_a_post_confirmation_frame_times_out_without_repeating_enter() {
    let (manager, mut rx) = delivery_fixture().await;
    manager
        .live
        .write()
        .await
        .get_mut("worker")
        .unwrap()
        .input
        .auto_resume_pending = true;
    let target = manager.delivery_target("worker").await.unwrap();
    let producer = manager.clone();
    let task = tokio::spawn(async move {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
        let resuming = Box::pin(producer.resume_until(&target, deadline));
        producer.release_input_after(&target, resuming).await;
    });
    let mut fences = 0;
    let mut enters = 0;
    while fences < 2 {
        let input = tokio::time::timeout(Duration::from_secs(20), rx.recv())
            .await
            .unwrap()
            .unwrap();
        match input.command {
            Input::Keys { keys, .. } if keys == ["Enter"] => enters += 1,
            Input::Fence(done) => {
                fences += 1;
                if fences == 1 {
                    let mut emu = crate::emu::SessionEmu::new(80, 24);
                    emu.feed(b"Resume session: saved conversation");
                    manager.apply_frame("worker", emu.render()).await;
                }
                done.send(()).unwrap();
            }
            _ => {}
        }
    }
    assert_eq!(enters, 2);
    assert!(
        manager.live.read().await["worker"]
            .input
            .auto_resume_pending
    );
    task.await.unwrap();
    assert!(
        !manager.live.read().await["worker"]
            .input
            .auto_resume_pending
    );
    assert!(matches!(
        rx.try_recv().unwrap().command,
        Input::Keys { keys, literal: false } if keys == ["Escape"]
    ));
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn followup_reopens_a_finished_worker_task_for_another_result() {
    use crate::tasks::Status;
    let (manager, _rx, task) = task_worker_delivery_fixture().await;
    let (worker, worker_id) = ("worker", task.to_id.clone());
    manager
        .task_store()
        .update_task_async(
            &worker_id,
            worker,
            &task.id,
            Status::Done,
            Some("first".into()),
        )
        .await
        .unwrap();
    let app = crate::application::Application::from_runtime(&manager);
    spawn_followup_receiver(&manager).await;
    crate::application::worker_tasks::followup(
        &app,
        &crate::credentials::Cap::Root,
        Some(app.config_authority.root_generation()),
        Some(crate::tasks::HOST.into()),
        task.id.clone(),
        "Fix the test".into(),
    )
    .await
    .unwrap();
    let reopened = manager
        .task_store()
        .task_any_async(&task.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reopened.status, Status::Queued);
    assert_eq!(reopened.history.last().unwrap().sender, crate::tasks::HOST);
    for (status, note) in [
        (Status::Accepted, None),
        (Status::Working, Some("fixing")),
        (Status::Done, Some("second")),
    ] {
        manager
            .task_store()
            .update_task_async(&worker_id, worker, &task.id, status, note.map(Into::into))
            .await
            .unwrap();
    }
    let revised = manager
        .task_store()
        .task_any_async(&task.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(revised.status, Status::Done);
    assert_eq!(revised.note.as_deref(), Some("second"));
}

#[tokio::test]
async fn startup_hold_ends_at_the_resume_deadline_when_the_initial_prompt_never_gets_ready() {
    let (manager, mut rx) = delivery_fixture_config(Config {
        sessions: vec![SessionCfg {
            name: "worker".into(),
            cmd: Some("test-agent".into()),
            initial_prompt: "Startup".into(),
            project: "repo".into(),
            ..Default::default()
        }],
        projects: vec![crate::config::ProjectCfg::at("repo", "/repo")],
        library: vec![crate::config::LibraryItemCfg::named("Startup").with_text("Read the task")],
        ..Default::default()
    })
    .await;
    manager
        .live
        .write()
        .await
        .get_mut("worker")
        .unwrap()
        .input
        .auto_resume_pending = true;
    let target = manager.delivery_target("worker").await.unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
    let producer = manager.clone();
    let task = tokio::spawn(async move {
        let resuming = Box::pin(producer.resume_until(&target, deadline));
        producer.release_input_after(&target, resuming).await;
    });

    let mut fences = 0;
    while fences < 3 {
        let input = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .expect("resume and the initial fence fit in the deadline")
            .unwrap();
        let Input::Fence(done) = input.command else {
            continue;
        };
        fences += 1;
        if fences < 3 {
            let mut emu = crate::emu::SessionEmu::new(80, 24);
            emu.feed(if fences == 1 {
                b"Resume session: saved conversation".as_slice()
            } else {
                b"\x1b[?2004hresumed> ".as_slice()
            });
            manager.apply_frame("worker", emu.render()).await;
        } else {
            manager.live.read().await["worker"]
                .capture
                .emu
                .as_ref()
                .unwrap()
                .lock()
                .unwrap()
                .feed(b"\x1b[?2004l");
        }
        done.send(()).unwrap();
    }

    tokio::time::timeout_at(deadline + Duration::from_secs(20), task)
        .await
        .expect("the input hold must end at the startup deadline")
        .unwrap();
    assert!(
        !manager.live.read().await["worker"]
            .input
            .auto_resume_pending
    );
    while let Ok(input) = rx.try_recv() {
        assert!(
            !matches!(input.command, Input::Paste { .. }),
            "the prompt must not be pasted into a composer that is not ready"
        );
    }
}

#[tokio::test]
async fn a_panicking_startup_delivery_releases_the_held_input() {
    let (manager, _rx) = delivery_fixture().await;
    let target = manager.delivery_target("worker").await.unwrap();
    manager
        .live
        .write()
        .await
        .get_mut("worker")
        .unwrap()
        .input
        .auto_resume_pending = true;
    manager
        .release_input_after(&target, async { panic!("injected delivery panic") })
        .await;
    assert!(
        !manager.live.read().await["worker"]
            .input
            .auto_resume_pending
    );
}
