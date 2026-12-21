use super::super::lifecycle::stop::{DetachCause, ReaderDisposition, reset_process_state};
use super::*;
use crate::session::{AgentLifetime, SessionRole};

fn test_frame(text: &str, hash: u64) -> Frame {
    Frame {
        lines: vec![text.into()],
        content_hash: hash,
        activity_hash: hash,
        history: 0,
        scrolled: 0,
        cx: 0,
        cy: 0,
        cursor_shape: 0,
        cursor_blink: false,
        app_mouse: false,
        app_drag: false,
        alt_screen: false,
        title: String::new(),
        bell: false,
    }
}

#[tokio::test]
async fn stale_reader_cannot_mark_a_replacement_down() {
    let manager = crate::session::test_manager(Config::default());
    let current = Arc::new(());
    let stale = Arc::new(());
    let mut live = Live::new(SessionCfg::named("agent"));
    live.state = State::Working;
    live.capture.reader_token = Some(current.clone());
    live.capture.emu = Some(Arc::new(Mutex::new(SessionEmu::new(80, 24))));
    manager.live.write().await.insert("agent".into(), live);

    manager.mark_down("agent", &stale).await;

    let live = manager.live.read().await;
    assert_eq!(live["agent"].state, State::Working);
    assert!(live["agent"].capture.emu.is_some());
    assert!(
        live["agent"]
            .capture
            .reader_token
            .as_ref()
            .is_some_and(|token| Arc::ptr_eq(token, &current))
    );
}

#[tokio::test]
async fn current_reader_exit_resets_durable_process_state_once() {
    let manager = crate::session::test_manager(Config::default());
    let reader_token = Arc::new(());
    let mut live = Live::new(SessionCfg::named("agent"));
    live.state = State::Working;
    live.bell = true;
    live.input.auto_resume_pending = true;
    live.capture.emu = Some(Arc::new(Mutex::new(SessionEmu::new(80, 24))));
    live.capture.reader_token = Some(reader_token.clone());
    live.capture.reader = Some(tokio::spawn(std::future::pending()));
    live.input.sender = Some(mpsc::unbounded_channel().0);
    manager.live.write().await.insert("agent".into(), live);

    let plan = {
        let mut live = manager.live.write().await;
        manager.detach_live_locked(
            &mut live,
            "agent",
            &DetachCause::ProcessExit { reader_token },
        )
    };
    assert!(matches!(
        plan.as_ref().map(|plan| &plan.reader),
        Some(ReaderDisposition::CompletingCurrent(_))
    ));

    {
        let live = manager.live.read().await;
        let live = &live["agent"];
        assert_eq!(live.state, State::Down);
        assert!(!live.bell);
        assert!(!live.input.auto_resume_pending);
        assert!(live.capture.emu.is_none());
        assert!(live.capture.reader_token.is_none());
        assert!(live.input.sender.is_none());
    }

    manager.execute_cleanup(plan.unwrap()).await.unwrap();
    assert!(manager.live.read().await.contains_key("agent"));
}

#[tokio::test]
async fn applying_a_frame_updates_state_screen_and_bell_events() {
    let manager = crate::session::test_manager(Config::default());
    manager
        .live
        .write()
        .await
        .insert("agent".into(), Live::new(SessionCfg::named("agent")));
    let mut events = manager.application.subscribe();
    // Frames stream only to panes a client watches.
    let _watch = manager.watching("agent");
    let frame = Frame {
        lines: vec!["hello".into()],
        content_hash: 0,
        activity_hash: 0,
        history: 0,
        scrolled: 0,
        cx: 2,
        cy: 0,
        cursor_shape: 1,
        cursor_blink: true,
        app_mouse: false,
        app_drag: false,
        alt_screen: false,
        title: "shell".into(),
        bell: true,
    };

    manager.apply_frame("agent", frame).await;
    let live = manager.live.read().await;
    let live = live.get("agent").unwrap();
    assert_eq!(live.state, State::Working);
    assert_eq!(live.seq, 1);
    assert!(live.bell);
    assert_eq!(
        live.screen
            .as_ref()
            .unwrap()
            .lines
            .iter()
            .map(AsRef::as_ref)
            .collect::<Vec<&str>>(),
        ["hello"]
    );

    assert!(
        matches!(events.try_recv(), Ok(event) if matches!(event.event(), Event::Screen { .. }))
    );
    assert!(
        matches!(events.try_recv(), Ok(event) if matches!(event.event(), Event::Sessions { .. }))
    );
    // A latched bell on an agent asks for input: it stays pending until the agent works
    // again or the user dismisses it.
    assert!(
        matches!(events.try_recv(), Ok(event) if matches!(event.event(), Event::Attention { pending } if pending.len() == 1))
    );
    assert!(
        matches!(events.try_recv(), Ok(event) if matches!(event.event(), Event::InboxChanged { .. }))
    );
    assert!(matches!(
        events.try_recv(),
        Ok(event) if matches!(event.event(), Event::Notification { notification } if notification.session == "agent" && notification.persistent)
    ));

    manager
        .apply_frame(
            "agent",
            Frame {
                lines: vec!["hello".into()],
                content_hash: 0,
                activity_hash: 0,
                history: 0,
                scrolled: 0,
                cx: 2,
                cy: 0,
                cursor_shape: 1,
                cursor_blink: true,
                app_mouse: false,
                app_drag: false,
                alt_screen: false,
                title: "shell".into(),
                bell: false,
            },
        )
        .await;
    assert_eq!(manager.live.read().await["agent"].seq, 1);
    assert!(events.try_recv().is_err());
}

/// One-line agent frame; its activity hash follows the printed line, never the title.
fn agent_frame(line: &str, title: &str, bell: bool) -> Frame {
    let printed = line.bytes().map(u64::from).sum();
    Frame {
        lines: vec![line.into()],
        content_hash: printed,
        activity_hash: printed,
        history: 0,
        scrolled: 0,
        cx: 0,
        cy: 0,
        cursor_shape: 1,
        cursor_blink: true,
        app_mouse: false,
        app_drag: false,
        alt_screen: false,
        title: title.into(),
        bell,
    }
}

#[tokio::test]
async fn an_agent_back_at_work_resolves_its_needs_input_alert_and_bell() {
    let manager = crate::session::test_manager(Config::default());
    manager
        .live
        .write()
        .await
        .insert("agent".into(), Live::new(SessionCfg::named("agent")));
    let frame = agent_frame;
    let needs_input = || {
        manager
            .notifications()
            .pending()
            .iter()
            .filter(|view| {
                view.kind == crate::application::notifications::NotificationKind::NeedsInput
            })
            .count()
    };
    let idle = || async {
        manager.live.write().await.get_mut("agent").unwrap().state = State::Idle;
    };
    manager
        .apply_frame("agent", frame("Allow edit?", "agent", true))
        .await;
    assert_eq!(needs_input(), 1);
    // A frame that keeps it working is not an answer.
    manager
        .apply_frame("agent", frame("Allow edit? ", "agent", false))
        .await;
    assert_eq!(needs_input(), 1);

    // Idle on the prompt, only the title changes: still waiting for the user, though the
    // title alone makes it Working.
    idle().await;
    manager
        .apply_frame("agent", frame("Allow edit? ", "⠋ agent", false))
        .await;
    assert_eq!(needs_input(), 1);
    manager
        .apply_frame("agent", frame("Allow edit? ", "⠙ agent", false))
        .await;
    assert_eq!(needs_input(), 1);

    // The user's answer then starts it printing again, with no idle state in between.
    manager
        .apply_frame("agent", frame("Editing…", "⠹ agent", false))
        .await;
    assert_eq!(needs_input(), 0);
    assert!(
        !manager.bell_for_test("agent").await,
        "the next prompt rings anew"
    );

    // A bell that comes with the work still raises its alert.
    idle().await;
    manager
        .apply_frame("agent", frame("Allow again?", "agent", true))
        .await;
    assert_eq!(needs_input(), 1);
}

#[tokio::test]
async fn delivered_user_input_resolves_only_the_prompt_it_answered() {
    // No tmux server on this socket: a send without the test sink fails.
    let manager = crate::session::test_manager_with_socket(
        Config::default(),
        format!("slopd-answer-{}", uuid::Uuid::new_v4()),
    );
    let (tx, mut queued) = tokio::sync::mpsc::unbounded_channel();
    let mut live = Live::new(SessionCfg::named("agent"));
    live.input.sender = Some(tx);
    manager.live.write().await.insert("agent".into(), live);
    let (identity, run) = {
        let live = manager.live.read().await;
        (live["agent"].cfg.state_id.clone(), live["agent"].run_id)
    };
    let pending = || manager.notifications().needs_input("agent");
    let typed = |keys: &[&str]| keys.iter().map(|key| (*key).to_owned()).collect();

    manager
        .apply_frame("agent", agent_frame("Allow edit?", "agent", true))
        .await;
    let first = pending().unwrap();

    // Typed while the prompt is pending, but tmux refuses it: the prompt stays.
    manager.send_keys("agent", typed(&["y"]), true).await;
    let refused = queued.try_recv().unwrap();
    assert_eq!(refused.prompt, Some(1));
    manager
        .dispatch_queued_input("agent", &identity, run, refused)
        .await;
    assert_eq!(pending(), Some(first));
    assert!(manager.bell_for_test("agent").await);

    // Typed again; before it is delivered, a new prompt replaces the first.
    manager.send_keys("agent", typed(&["y"]), true).await;
    let stale = queued.try_recv().unwrap();
    manager.clear_bell("agent").await;
    manager
        .apply_frame("agent", agent_frame("Allow write?", "agent", true))
        .await;
    let second = pending().unwrap();
    assert_ne!(second, first);
    let (sink, mut delivered) = tokio::sync::mpsc::unbounded_channel();
    *manager.input_sink.lock().unwrap() = Some(sink);
    manager
        .dispatch_queued_input("agent", &identity, run, stale)
        .await;
    delivered.try_recv().unwrap();
    assert_eq!(
        pending(),
        Some(second),
        "the newer prompt is not answered yet"
    );
    assert!(manager.bell_for_test("agent").await);

    // Empty keys and daemon pastes answer nothing; a user's paste does.
    manager.send_keys("agent", Vec::new(), true).await;
    assert!(queued.try_recv().unwrap().prompt.is_none());
    manager.paste("agent", "startup prompt").await.unwrap();
    assert!(queued.try_recv().unwrap().prompt.is_none());
    manager.paste_typed("agent", "yes").await.unwrap();
    let answer = queued.try_recv().unwrap();
    assert_eq!(answer.prompt, Some(2));

    // Delivered to a replaced run, it is discarded and answers nothing.
    manager
        .dispatch_queued_input(
            "agent",
            &identity,
            run + 1,
            QueuedInput {
                prompt: Some(2),
                ..QueuedInput::new(Input::Keys {
                    keys: typed(&["y"]),
                    literal: true,
                })
            },
        )
        .await;
    assert_eq!(pending(), Some(second));

    // Delivered to the run it was typed for: the prompt resolves, the next bell rings anew.
    manager
        .dispatch_queued_input("agent", &identity, run, answer)
        .await;
    assert_eq!(pending(), None);
    assert!(!manager.bell_for_test("agent").await);
}

#[tokio::test]
async fn metadata_only_frame_updates_the_screen_and_emits_no_content_change() {
    let manager = crate::session::test_manager(Config::default());
    manager
        .live
        .write()
        .await
        .insert("agent".into(), Live::new(SessionCfg::named("agent")));
    let mut events = manager.application.subscribe();
    // Frames stream only to panes a client watches.
    let _watch = manager.watching("agent");
    let frame = |cx: u16, title: &str, app_mouse: bool| Frame {
        lines: vec!["same".into()],
        content_hash: 7,
        activity_hash: 7,
        history: 0,
        scrolled: 0,
        cx,
        cy: 0,
        cursor_shape: 2,
        cursor_blink: false,
        app_mouse,
        app_drag: false,
        alt_screen: false,
        title: title.into(),
        bell: false,
    };

    manager.apply_frame("agent", frame(1, "old", false)).await;
    while events.try_recv().is_ok() {}
    title_push_interval_passed(&manager);
    manager.apply_frame("agent", frame(4, "new", true)).await;

    let live = manager.live.read().await;
    let screen = live["agent"].screen.as_ref().unwrap();
    assert_eq!(live["agent"].seq, 2);
    assert_eq!((screen.cx, screen.cy), (4, 0));
    assert_eq!(screen.title, "new");
    assert!(screen.app_mouse);
    assert!(
        matches!(events.try_recv(), Ok(event) if matches!(event.event(), Event::Screen { .. }))
    );
    assert!(matches!(
        events.try_recv(),
        Ok(event) if matches!(event.event(), Event::SessionTitles { titles } if titles[0].title == "new")
    ));
    assert!(events.try_recv().is_err());
}

/// A delta that read title A must not reach the bus after a list that read the newer B:
/// the outbox lets a later list supersede a delta, so the late delta would revert B.
#[tokio::test]
async fn a_list_waits_for_a_title_delta_that_read_its_rows_first() {
    let manager = crate::session::test_manager(Config::default());
    manager
        .live
        .write()
        .await
        .insert("agent".into(), Live::new(SessionCfg::named("agent")));
    manager
        .apply_frame(
            "agent",
            Frame {
                title: "A".into(),
                ..test_frame("same", 7)
            },
        )
        .await;
    let mut events = manager.application.subscribe();

    let reached = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    manager
        .title_pushes
        .pause_next_delta(reached.clone(), release.clone());
    let delta = tokio::spawn({
        let manager = manager.clone();
        async move { manager.announce_titles(vec!["agent".into()]).await }
    });
    reached.notified().await;
    manager
        .live
        .write()
        .await
        .get_mut("agent")
        .unwrap()
        .screen
        .as_mut()
        .unwrap()
        .title = "B".into();
    let list = tokio::spawn({
        let manager = manager.clone();
        async move { manager.announce_sessions().await }
    });
    // The list publisher runs as far as it can while the delta is parked.
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    assert!(events.try_recv().is_err(), "the list overtook the delta");
    release.notify_one();
    delta.await.unwrap();
    list.await.unwrap();

    let titles: Vec<String> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event.event() {
            Event::SessionTitles { titles } => Some(titles[0].title.clone()),
            Event::Sessions { sessions } => Some(sessions[0].runtime.title.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(titles, ["A", "B"]);
}

/// Drop any waiting title move and age the last delta past the interval.
fn title_push_interval_passed(manager: &SessionRuntime) {
    let now = tokio::time::Instant::now();
    let interval = crate::session::title_pushes::TITLE_PUSH_INTERVAL;
    manager
        .title_pushes
        .sent_at(now.checked_sub(interval).unwrap_or(now));
}

#[tokio::test]
async fn title_animation_sends_title_deltas_only_when_the_listed_title_changes_and_never_a_list() {
    use crate::session::title_pushes::TITLE_PUSH_INTERVAL;
    for (label, announced) in [(None, true), (Some("Named"), false)] {
        let manager = crate::session::test_manager(Config::default());
        manager.live.write().await.insert(
            "agent".into(),
            Live::new(SessionCfg {
                name: "agent".into(),
                label: label.map(str::to_owned),
                ..Default::default()
            }),
        );
        let mut events = manager.application.subscribe();
        // Frames stream only to panes a client watches.
        let _watch = manager.watching("agent");
        let frame = |title: &str| Frame {
            title: title.into(),
            ..test_frame("same", 7)
        };
        // (lists, title deltas) published since the last look.
        let pushes = |events: &mut tokio::sync::broadcast::Receiver<_>| {
            std::iter::from_fn(|| events.try_recv().ok()).fold(
                (0, 0),
                |(lists, deltas), event: std::sync::Arc<crate::application::EventMessage>| {
                    match event.event() {
                        Event::Sessions { .. } => (lists + 1, deltas),
                        Event::SessionTitles { titles } => {
                            assert_eq!(titles.len(), 1);
                            assert_eq!(titles[0].name, "agent");
                            (lists, deltas + 1)
                        }
                        _ => (lists, deltas),
                    }
                },
            )
        };
        // Settle the activity transition first, so only the title moves afterwards.
        manager.apply_frame("agent", frame("⠋ Working")).await;
        manager.apply_frame("agent", frame("⠙ Working")).await;
        title_push_interval_passed(&manager);
        while events.try_recv().is_ok() {}

        manager.apply_frame("agent", frame("⠹ Working")).await;
        assert!(
            matches!(events.try_recv(), Ok(event) if matches!(event.event(), Event::Screen { .. }))
        );
        assert_eq!(
            pushes(&mut events),
            (0, usize::from(announced)),
            "label {label:?}"
        );

        // Look after every frame: each streams a Screen, and 20 of them would overflow
        // the test bus, whose lag ends `pushes` early and hides later events.
        let mut animated = (0, 0);
        for step in 0..20 {
            let spinner = ["⠸ Working", "⠼ Working"][step % 2];
            manager.apply_frame("agent", frame(spinner)).await;
            let (lists, deltas) = pushes(&mut events);
            animated = (animated.0 + lists, animated.1 + deltas);
        }
        assert_eq!(animated, (0, 0), "label {label:?}");
        let due = manager
            .title_pushes
            .take_due(tokio::time::Instant::now() + TITLE_PUSH_INTERVAL);
        assert_eq!(!due.is_empty(), announced, "label {label:?}");
        manager.announce_titles(due).await;
        assert_eq!(
            pushes(&mut events),
            (0, usize::from(announced)),
            "label {label:?}"
        );
    }
}

#[tokio::test]
async fn cursor_only_frame_does_not_keep_a_quiet_session_working() {
    let manager = crate::session::test_manager(Config::default());
    manager
        .live
        .write()
        .await
        .insert("agent".into(), Live::new(SessionCfg::named("agent")));

    let mut emu = SessionEmu::new(80, 24);
    emu.feed(b"same\x1b[3 q");
    manager.apply_frame("agent", emu.render()).await;
    {
        let mut live = manager.live.write().await;
        let live = live.get_mut("agent").unwrap();
        live.last_change = 0;
        live.activity_at = None;
    }
    // TUIs change cursor visibility and style without changing their screen text.
    emu.feed(b"\x1b[?25l\x1b[6 q");
    manager.apply_frame("agent", emu.render()).await;
    {
        let live = manager.live.read().await;
        assert_eq!(live["agent"].state, State::Idle);
        assert_eq!(live["agent"].last_change, 0);
    }
    emu.feed(b"\x1b[?25h\x1b[3 q\x1b[5G");
    manager.apply_frame("agent", emu.render()).await;

    let live = manager.live.read().await;
    let live = live.get("agent").unwrap();
    assert_eq!(live.state, State::Idle);
    assert_eq!(live.last_change, 0);
    assert_eq!(live.seq, 3);
    assert_eq!(live.screen.as_ref().unwrap().cx, 4);
}

#[tokio::test]
async fn faint_prompt_particles_do_not_keep_a_quiet_session_working() {
    let manager = crate::session::test_manager(Config::default());
    let mut live = Live::new(SessionCfg::named("agent"));
    live.role = SessionRole::Agent(AgentLifetime::Temporary);
    manager.live.write().await.insert("agent".into(), live);
    let mut emu = SessionEmu::new(80, 24);
    // Captured prompt animation: background RGB 30, moving single-dot Braille
    // foreground RGB 13..28. Include a stale working match above the prompt.
    emu.feed(b"old output (esc to interrupt)\r\n\x1b[48;2;30;30;30m  Ask Codex to do anything");
    manager.apply_frame("agent", emu.render()).await;
    {
        let mut live = manager.live.write().await;
        let live = live.get_mut("agent").unwrap();
        live.last_change = 0;
        live.activity_at = None;
    }
    let mut events = manager.application.subscribe();
    // Frames stream only to panes a client watches.
    let _watch = manager.watching("agent");
    for (dot, gray) in [('⠁', 13), ('⠈', 28), ('⢀', 20), (' ', 20)] {
        emu.feed(format!("\x1b[2;1H\x1b[38;2;{gray};{gray};{gray}m{dot}").as_bytes());
        manager.apply_frame("agent", emu.render()).await;
        let live = manager.live.read().await;
        assert_eq!(live["agent"].state, State::Idle);
        assert_eq!(live["agent"].last_change, 0);
    }
    let mut idle_announced = false;
    let mut screens = 0;
    while let Ok(event) = events.try_recv() {
        match event.event() {
            Event::Sessions { sessions } => {
                idle_announced |= sessions
                    .iter()
                    .any(|s| s.name == "agent" && s.runtime.state == State::Idle);
            }
            Event::Screen { .. } => screens += 1,
            _ => {}
        }
    }
    assert!(idle_announced, "sidebar must receive the idle transition");
    assert_eq!(screens, 4, "cosmetic animation must still be rendered");
    // Real output away from the decorative prompt resumes activity immediately.
    emu.feed(b"\x1b[Hnew output");
    manager.apply_frame("agent", emu.render()).await;
    let live = manager.live.read().await;
    assert_eq!(live["agent"].state, State::Working);
    assert_ne!(live["agent"].last_change, 0);
}

#[tokio::test]
async fn applying_a_frame_uses_the_emulator_content_hash() {
    let manager = crate::session::test_manager(Config::default());
    manager
        .live
        .write()
        .await
        .insert("agent".into(), Live::new(SessionCfg::named("agent")));
    let mut events = manager.application.subscribe();
    // Frames stream only to panes a client watches.
    let _watch = manager.watching("agent");
    let frame = |content_hash| Frame {
        lines: vec!["same".into()],
        content_hash,
        activity_hash: content_hash,
        history: 0,
        scrolled: 0,
        cx: 0,
        cy: 0,
        cursor_shape: 0,
        cursor_blink: false,
        app_mouse: false,
        app_drag: false,
        alt_screen: false,
        title: String::new(),
        bell: false,
    };

    manager.apply_frame("agent", frame(11)).await;
    while events.try_recv().is_ok() {}
    manager.apply_frame("agent", frame(22)).await;

    assert_eq!(manager.live.read().await["agent"].seq, 2);
    assert!(
        matches!(events.try_recv(), Ok(event) if matches!(event.event(), Event::Screen { .. }))
    );
}

#[tokio::test]
async fn clearing_a_bell_is_idempotent_and_announces_the_change() {
    let manager = crate::session::test_manager(Config::default());
    let mut live = Live::new(SessionCfg::named("agent"));
    live.bell = true;
    manager.live.write().await.insert("agent".into(), live);
    let mut events = manager.application.subscribe();

    manager.clear_bell("agent").await;
    assert!(!manager.live.read().await["agent"].bell);
    assert!(
        matches!(events.try_recv(), Ok(event) if matches!(event.event(), Event::Sessions { .. }))
    );
    manager.clear_bell("agent").await;
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn capture_does_not_commit_after_run_replacement() {
    let manager = crate::session::test_manager(Config::default());
    manager
        .live
        .write()
        .await
        .insert("agent".into(), Live::new(SessionCfg::named("agent")));
    let frame = test_frame("old", 1);
    let previous = manager.frame_snapshot("agent").await.unwrap();
    let delta = manager.frame_delta(&previous, &frame);
    manager.live.write().await.get_mut("agent").unwrap().run_id += 1;
    assert!(matches!(
        manager
            .commit_frame("agent", &previous, frame, delta, None)
            .await,
        frame::FrameCommit::Superseded
    ));

    let live = manager.live.read().await;
    assert_eq!(live["agent"].seq, 0);
    assert!(live["agent"].screen.is_none());
}

#[tokio::test]
async fn an_input_trace_rides_only_the_published_frame_not_the_retained_screen() {
    let manager = crate::session::test_manager(Config::default());
    let mut live = Live::new(SessionCfg::named("agent"));
    let trace = Arc::new(crate::latency::InputTrace::new(
        "0123456789abcdef0123456789abcdef",
        crate::latency::now(),
    ));
    trace.dispatch();
    live.input.traces.add(live.run_id, trace);
    manager.live.write().await.insert("agent".into(), live);

    let mut traced = Vec::new();
    for (text, hash) in [("typed", 1), ("echoed", 2)] {
        let frame = test_frame(text, hash);
        let previous = manager.frame_snapshot("agent").await.unwrap();
        let delta = manager.frame_delta(&previous, &frame);
        let at = Some(crate::latency::now());
        let frame::FrameCommit::Applied(effects) = manager
            .commit_frame("agent", &previous, frame, delta, at)
            .await
        else {
            panic!("frame was not applied")
        };
        traced.push(effects.screen().unwrap().input_timings.len());
        // A later subscribe or scroll reads the retained screen.
        let retained = manager.screen("agent").await.unwrap();
        assert!(retained.input_timings.is_empty());
    }
    assert_eq!(traced, [1, 0]);
}

#[tokio::test]
async fn capture_does_not_revive_a_stopped_session() {
    let manager = crate::session::test_manager(Config::default());
    manager
        .live
        .write()
        .await
        .insert("agent".into(), Live::new(SessionCfg::named("agent")));
    manager.apply_frame("agent", test_frame("old", 1)).await;

    let frame = test_frame("stale", 2);
    let previous = manager.frame_snapshot("agent").await.unwrap();
    let delta = manager.frame_delta(&previous, &frame);
    reset_process_state(manager.live.write().await.get_mut("agent").unwrap());
    assert!(matches!(
        manager
            .commit_frame("agent", &previous, frame, delta, None)
            .await,
        frame::FrameCommit::Superseded
    ));

    let live = manager.live.read().await;
    assert_eq!(live["agent"].state, State::Down);
    assert_eq!(live["agent"].seq, 1);
    assert!(live["agent"].screen.is_none());
}

#[tokio::test]
async fn capture_retries_after_competing_idle_decay() {
    let manager = crate::session::test_manager(Config::default());
    let mut live = Live::new(SessionCfg::named("agent"));
    live.role = SessionRole::Agent(AgentLifetime::Temporary);
    manager.live.write().await.insert("agent".into(), live);
    manager.apply_frame("agent", test_frame("old", 1)).await;
    let mut events = manager.application.subscribe();
    // Frames stream only to panes a client watches.
    let _watch = manager.watching("agent");

    let reached = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    *manager.frame_commit_pause.lock().unwrap() = Some((reached.clone(), release.clone()));
    let capture = manager.apply_frame("agent", test_frame("new", 2));
    tokio::pin!(capture);
    tokio::select! { () = reached.notified() => {}, () = capture.as_mut() => panic!("capture committed before pause") }
    manager
        .live
        .write()
        .await
        .get_mut("agent")
        .unwrap()
        .set_state(State::Idle);
    release.notify_one();
    capture.await;

    let live = manager.live.read().await;
    assert_eq!(live["agent"].state, State::Working);
    assert_eq!(live["agent"].seq, 2);
    assert_eq!(
        live["agent"].screen.as_ref().unwrap().lines[0].as_ref(),
        "new"
    );
    assert!(
        matches!(events.try_recv(), Ok(event) if matches!(event.event(), Event::Screen { .. }))
    );
}

#[tokio::test]
async fn prompt_wording_does_not_override_activity() {
    let manager = crate::session::test_manager(Config::default());
    let mut live = Live::new(SessionCfg::named("agent"));
    live.role = SessionRole::Agent(AgentLifetime::Temporary);
    manager.live.write().await.insert("agent".into(), live);
    let frame = test_frame("Do you want to continue? ❯ 1. Yes (esc to interrupt)", 1);
    manager.apply_frame("agent", frame.clone()).await;
    assert_eq!(manager.live.read().await["agent"].state, State::Working);
    {
        let mut live = manager.live.write().await;
        let live = live.get_mut("agent").unwrap();
        live.last_change = 0;
        live.activity_at = None;
    }
    manager.apply_frame("agent", frame).await;
    assert_eq!(manager.live.read().await["agent"].state, State::Idle);
}

#[tokio::test]
async fn resize_during_a_render_keeps_frame_rows_and_the_bell() {
    let manager = crate::session::test_manager(Config::default());
    let emu = Arc::new(Mutex::new(SessionEmu::new(80, 24)));
    let mut row = Live::new(SessionCfg::named("agent"));
    row.role = SessionRole::Agent(AgentLifetime::Temporary);
    row.set_state(State::Working);
    row.capture.emu = Some(emu.clone());
    manager.live.write().await.insert("agent".into(), row);
    let reached = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    *manager.frame_commit_pause.lock().unwrap() = Some((reached.clone(), release.clone()));
    emu.lock().unwrap().feed(b"output\x07");
    let capture = manager.render_and_broadcast("agent", &emu);
    tokio::pin!(capture);
    tokio::select! { () = reached.notified() => {}, () = capture.as_mut() => panic!("capture finished before resize") }
    let resize = {
        let manager = manager.clone();
        tokio::spawn(async move { manager.resize("agent", 100, 30).await })
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        while manager.live.read().await["agent"].rows != 30 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    release.notify_one();
    capture.await;
    resize.await.unwrap().unwrap();

    let live = manager.live.read().await;
    let screen = live["agent"].screen.as_ref().unwrap();
    assert_eq!(screen.lines.len(), usize::from(screen.rows));
    assert_eq!((screen.cols, screen.rows), (100, 30));
    assert!(live["agent"].bell, "the superseded capture's bell was lost");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resize_publishes_dimensions_without_holding_the_live_lock_on_a_busy_emulator() {
    let manager = crate::session::test_manager(Config::default());
    let emu = Arc::new(Mutex::new(SessionEmu::new(80, 24)));
    let mut row = Live::new(SessionCfg::named("agent"));
    row.set_state(State::Working);
    row.capture.emu = Some(emu.clone());
    manager.live.write().await.insert("agent".into(), row);

    // Another thread holds the emulator, as a reader feeding a large burst would.
    let (held, holding) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let holder = {
        let emu = emu.clone();
        std::thread::spawn(move || {
            let _busy = emu.lock().unwrap();
            held.send(()).unwrap();
            released.recv().unwrap();
        })
    };
    holding.recv().unwrap();
    let resize = {
        let manager = manager.clone();
        tokio::spawn(async move { manager.resize("agent", 100, 30).await })
    };
    // Probe synchronously: a worker blocked under the live lock can stall runtime timers.
    let published = (0..500).any(|_| {
        let seen = manager
            .live
            .try_read()
            .is_ok_and(|live| live["agent"].rows == 30);
        if !seen {
            std::thread::sleep(Duration::from_millis(10));
        }
        seen
    });
    // Other sessions' writers are not blocked behind this emulator either.
    let writable = published && manager.live.try_write().is_ok();
    release.send(()).unwrap();
    holder.join().unwrap();
    assert!(
        published && writable,
        "the live lock stayed held while the resize waited on the emulator"
    );

    resize.await.unwrap().unwrap();
    let screen = manager.screen("agent").await.unwrap();
    assert_eq!((screen.cols, screen.rows), (100, 30));
    assert_eq!(screen.lines.len(), 30);
}

#[tokio::test]
async fn a_render_while_the_mirror_is_being_sized_waits_and_keeps_the_bell() {
    let manager = crate::session::test_manager(Config::default());
    let emu = Arc::new(Mutex::new(SessionEmu::new(80, 24)));
    let mut row = Live::new(SessionCfg::named("agent"));
    row.role = SessionRole::Agent(AgentLifetime::Temporary);
    row.set_state(State::Working);
    row.capture.emu = Some(emu.clone());
    manager.live.write().await.insert("agent".into(), row);
    emu.lock().unwrap().feed(b"output\x07");

    // The window a resize leaves between publishing dimensions and sizing the mirror.
    {
        let mut live = manager.live.write().await;
        let row = live.get_mut("agent").unwrap();
        (row.cols, row.rows) = (100, 30);
        row.capture.sizing = true;
    }
    manager.render_and_broadcast("agent", &emu).await;
    assert!(
        manager.screen("agent").await.is_none(),
        "new dimensions paired with old rows"
    );

    emu.lock().unwrap().resize(100, 30);
    {
        let mut live = manager.live.write().await;
        live.get_mut("agent").unwrap().capture.sizing = false;
    }
    manager.render_and_broadcast("agent", &emu).await;
    let screen = manager.screen("agent").await.unwrap();
    assert_eq!((screen.cols, screen.rows), (100, 30));
    assert_eq!(screen.lines.len(), 30);
    assert!(
        manager.live.read().await["agent"].bell,
        "the waiting render consumed the bell"
    );
}

#[tokio::test]
async fn capture_cannot_commit_to_a_replacement_with_matching_counters() {
    for replaced_emulator in [false, true] {
        let manager = crate::session::test_manager(Config::default());
        let emu = Arc::new(Mutex::new(SessionEmu::new(80, 24)));
        let mut row = Live::new(SessionCfg::named("agent"));
        row.role = SessionRole::Agent(AgentLifetime::Temporary);
        row.capture.emu = Some(emu.clone());
        manager.live.write().await.insert("agent".into(), row);
        let reached = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        *manager.frame_commit_pause.lock().unwrap() = Some((reached.clone(), release.clone()));
        emu.lock().unwrap().feed(b"old output");
        let capture = manager.render_and_broadcast("agent", &emu);
        tokio::pin!(capture);
        tokio::select! { () = reached.notified() => {}, () = capture.as_mut() => panic!("capture finished before replacement") }
        {
            let mut live = manager.live.write().await;
            let cfg = if replaced_emulator {
                live["agent"].cfg.clone()
            } else {
                SessionCfg::named("agent")
            };
            let mut replacement = Live::new(cfg);
            replacement.capture.emu = Some(Arc::new(Mutex::new(SessionEmu::new(80, 24))));
            live.insert("agent".into(), replacement);
        }
        release.notify_one();
        capture.await;
        assert!(manager.screen("agent").await.is_none());
        assert_eq!(manager.live.read().await["agent"].state, State::Down);
    }
}

#[tokio::test]
async fn mirror_titles_tmux_cannot_hold_survive_into_the_recovery_capture() {
    let socket = crate::test_support::TmuxSocket::new();
    let manager = crate::session::test_manager_with_socket(Config::default(), socket.path.clone());
    manager.tmux.ensure_server().await.unwrap();
    manager
        .tmux
        .spawn("agent", "/tmp", 80, 24, &["cat".into()], true)
        .await
        .unwrap();
    let emu = Arc::new(Mutex::new(SessionEmu::new(80, 24)));
    let mut row = Live::new(SessionCfg::named("agent"));
    row.role = SessionRole::Agent(AgentLifetime::Temporary);
    row.capture.emu = Some(emu.clone());
    manager.live.write().await.insert("agent".into(), row);
    let query = |args: &'static [&'static str]| {
        let path = socket.path.clone();
        async move {
            let out = tokio::process::Command::new("tmux")
                .args(["-S", &path])
                .args(args)
                .output()
                .await
                .unwrap();
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        }
    };
    let tty = query(&["display", "-p", "-t", "=agent:.0", "#{pane_tty}"]).await;
    // The pane and the mirror see the same output, as with an attached reader.
    let output = |bytes: &'static [u8]| {
        let manager = manager.clone();
        let emu = emu.clone();
        let tty = tty.clone();
        async move {
            std::fs::write(&tty, bytes).unwrap();
            emu.lock().unwrap().feed(bytes);
            tokio::time::sleep(Duration::from_millis(200)).await;
            manager.render_and_broadcast("agent", &emu).await;
        }
    };
    let recovered = || async { manager.tmux.capture("agent", 0).await.unwrap().title };

    output(b"start").await;
    output(b"\x1bkshell\x1b\\").await;
    assert_eq!(recovered().await, "shell");
    output(b"\x1b]0;\x07").await;
    assert_eq!(recovered().await, "");
    output(b"\x1b]2;issue #12\x07").await;
    assert_eq!(recovered().await, "issue #12");
    // A server that keeps the title itself is left unmarked: no tmux work per frame.
    let marked = query(&[
        "show-options",
        "-wqv",
        "-t",
        "=agent:",
        "@slopworld_title_marked",
    ])
    .await;
    let needs_mark = manager.tmux.title_needs_mark("issue #12");
    assert_eq!(marked == "1", needs_mark, "marked {marked:?}");
    output(b"\x1b]2;plain\x07").await;
    assert_eq!(recovered().await, "plain");
    assert_eq!(
        query(&[
            "show-options",
            "-wqv",
            "-t",
            "=agent:",
            "@slopworld_title_marked"
        ])
        .await,
        "",
        "a title tmux holds drops the mark"
    );
}

fn needs_input_entry(manager: &SessionRuntime) -> Option<u64> {
    manager.notifications().needs_input("agent")
}

async fn prompting_agent() -> Arc<SessionRuntime> {
    let manager = crate::session::test_manager(Config::default());
    manager
        .live
        .write()
        .await
        .insert("agent".into(), Live::new(SessionCfg::named("agent")));
    manager
        .apply_frame("agent", agent_frame("Allow edit?", "agent", true))
        .await;
    manager.live.write().await.get_mut("agent").unwrap().state = State::Idle;
    manager
}

#[tokio::test]
async fn a_quiet_resize_is_no_answer_to_a_prompt() {
    let manager = prompting_agent().await;
    let prompt = needs_input_entry(&manager).unwrap();
    // The resize renders the mirror at new dimensions: its hash moves, nothing was printed.
    manager.live.write().await.get_mut("agent").unwrap().cols += 20;
    manager
        .apply_frame(
            "agent",
            Frame {
                content_hash: 999,
                activity_hash: 999,
                ..agent_frame("Allow edit?", "agent", false)
            },
        )
        .await;
    assert_eq!(needs_input_entry(&manager), Some(prompt));
    assert!(manager.bell_for_test("agent").await);
    // Real output after it still answers, with no idle state in between.
    manager
        .apply_frame("agent", agent_frame("Editing…", "agent", false))
        .await;
    assert_eq!(needs_input_entry(&manager), None);
    assert!(!manager.bell_for_test("agent").await);
}

#[tokio::test]
async fn a_delayed_resume_resolves_only_the_prompt_pending_at_its_commit() {
    let manager = prompting_agent().await;
    let first = needs_input_entry(&manager).unwrap();
    let previous = manager.frame_snapshot("agent").await.unwrap();
    let resumed = manager
        .apply_captured_frame(
            "agent",
            agent_frame("Editing…", "agent", false),
            None,
            previous,
        )
        .await
        .unwrap();
    // Before that frame publishes, the agent rings again.
    manager
        .apply_frame("agent", agent_frame("Allow write?", "agent", true))
        .await;
    let second = needs_input_entry(&manager).unwrap();
    assert_ne!(second, first);
    manager.publish_frame_effects("agent", resumed).await;
    assert_eq!(needs_input_entry(&manager), Some(second));
    assert!(manager.bell_for_test("agent").await);
}

/// A working agent with a queued-input channel whose deliveries the test sink takes:
/// the manager, the queue, the run's identity and ID, and the delivered commands.
async fn agent_with_input() -> (
    Arc<SessionRuntime>,
    tokio::sync::mpsc::UnboundedReceiver<QueuedInput>,
    (String, u64),
    tokio::sync::mpsc::UnboundedReceiver<Input>,
) {
    let manager = crate::session::test_manager(Config::default());
    let (tx, queued) = tokio::sync::mpsc::unbounded_channel();
    let mut live = Live::new(SessionCfg::named("agent"));
    live.input.sender = Some(tx);
    manager.live.write().await.insert("agent".into(), live);
    let (sink, delivered) = tokio::sync::mpsc::unbounded_channel();
    *manager.input_sink.lock().unwrap() = Some(sink);
    manager
        .apply_frame("agent", agent_frame("Thinking…", "agent", false))
        .await;
    let run = {
        let live = manager.live.read().await;
        (live["agent"].cfg.state_id.clone(), live["agent"].run_id)
    };
    (manager, queued, run, delivered)
}

#[tokio::test]
async fn input_delivered_before_its_prompt_publishes_answers_it() {
    let (manager, mut queued, (identity, run), mut delivered) = agent_with_input().await;
    assert_eq!(
        manager.live.read().await["agent"].state,
        State::Working,
        "the agent stays at work throughout"
    );
    // The prompt's frame commits; its screen goes out before its notice is raised.
    let previous = manager.frame_snapshot("agent").await.unwrap();
    let prompt = manager
        .apply_captured_frame(
            "agent",
            agent_frame("Allow edit?", "agent", true),
            None,
            previous,
        )
        .await
        .unwrap();
    // The user answers in that gap: no entry is pending yet, the prompt is.
    manager.send_keys("agent", vec!["y".into()], true).await;
    let answer = queued.try_recv().unwrap();
    assert!(
        answer.prompt.is_some(),
        "the prompt is pending before its entry exists"
    );
    manager
        .dispatch_queued_input("agent", &identity, run, answer)
        .await;
    delivered.try_recv().unwrap();

    manager.publish_frame_effects("agent", prompt).await;
    assert_eq!(
        needs_input_entry(&manager),
        None,
        "an answered prompt raises no alert"
    );
    assert!(
        !manager.bell_for_test("agent").await,
        "the next prompt rings anew"
    );
    // The agent keeps working, with no idle state to resolve anything: nothing appears.
    manager
        .apply_frame("agent", agent_frame("Editing…", "agent", false))
        .await;
    assert_eq!(needs_input_entry(&manager), None);
    // The next prompt raises its own alert.
    manager
        .apply_frame("agent", agent_frame("Allow write?", "agent", true))
        .await;
    assert!(needs_input_entry(&manager).is_some());
}

#[tokio::test]
async fn input_typed_before_its_prompt_publishes_answers_it_once_delivered() {
    let (manager, mut queued, (identity, run), mut delivered) = agent_with_input().await;
    let previous = manager.frame_snapshot("agent").await.unwrap();
    let prompt = manager
        .apply_captured_frame(
            "agent",
            agent_frame("Allow edit?", "agent", true),
            None,
            previous,
        )
        .await
        .unwrap();
    // Typed in the gap, delivered after the notice was raised.
    manager.send_keys("agent", vec!["y".into()], true).await;
    let answer = queued.try_recv().unwrap();
    manager.publish_frame_effects("agent", prompt).await;
    assert!(needs_input_entry(&manager).is_some());
    assert!(manager.bell_for_test("agent").await);
    manager
        .dispatch_queued_input("agent", &identity, run, answer)
        .await;
    delivered.try_recv().unwrap();
    assert_eq!(needs_input_entry(&manager), None);
    assert!(!manager.bell_for_test("agent").await);
}

#[tokio::test]
async fn input_typed_before_a_newer_prompt_leaves_that_prompt_pending() {
    let (manager, mut queued, (identity, run), mut delivered) = agent_with_input().await;
    manager
        .apply_frame("agent", agent_frame("Allow edit?", "agent", true))
        .await;
    manager.send_keys("agent", vec!["y".into()], true).await;
    let answer = queued.try_recv().unwrap();
    // A newer prompt commits before that input is delivered; its notice is not out yet.
    manager.clear_bell("agent").await;
    let previous = manager.frame_snapshot("agent").await.unwrap();
    let newer = manager
        .apply_captured_frame(
            "agent",
            agent_frame("Allow write?", "agent", true),
            None,
            previous,
        )
        .await
        .unwrap();
    manager
        .dispatch_queued_input("agent", &identity, run, answer)
        .await;
    delivered.try_recv().unwrap();
    manager.publish_frame_effects("agent", newer).await;
    assert!(
        needs_input_entry(&manager).is_some(),
        "the newer prompt is unanswered"
    );
    assert!(manager.bell_for_test("agent").await);
}

/// Commit a frame for `agent` without publishing it.
async fn commit_only(manager: &SessionRuntime, frame: Frame) -> super::frame::FrameEffects {
    let previous = manager.frame_snapshot("agent").await.unwrap();
    manager
        .apply_captured_frame("agent", frame, None, previous)
        .await
        .unwrap()
}

/// Needs-input notifications emitted so far.
fn needs_input_events(
    events: &mut tokio::sync::broadcast::Receiver<Arc<crate::application::EventMessage>>,
) -> usize {
    let mut count = 0;
    while let Ok(message) = events.try_recv() {
        if matches!(message.event(), Event::Notification { notification }
            if notification.kind == crate::application::notifications::NotificationKind::NeedsInput)
        {
            count += 1;
        }
    }
    count
}

#[tokio::test(flavor = "current_thread")]
async fn input_delivered_while_a_prompt_reads_its_settings_raises_no_alert() {
    let (manager, mut queued, (identity, run), mut delivered) = agent_with_input().await;
    let mut events = manager.application.subscribe();
    let mut prompt = commit_only(&manager, agent_frame("Allow edit?", "agent", true)).await;
    let notice = prompt.take_notices().pop().unwrap();
    manager.send_keys("agent", vec!["y".into()], true).await;
    let answer = queued.try_recv().unwrap();

    // The notice waits for its settings.
    let settings = manager.config_authority.write().await;
    let raising = tokio::spawn({
        let manager = manager.clone();
        async move { manager.raise_session_notice(notice).await }
    });
    tokio::task::yield_now().await;
    // Meanwhile the answer is delivered (its announcement may wait for the config too).
    let delivering = tokio::spawn({
        let manager = manager.clone();
        async move {
            manager
                .dispatch_queued_input("agent", &identity, run, answer)
                .await
        }
    });
    while manager.bell_for_test("agent").await {
        tokio::task::yield_now().await;
    }
    delivered.try_recv().unwrap();
    drop(settings);
    raising.await.unwrap();
    delivering.await.unwrap();

    assert_eq!(needs_input_events(&mut events), 0, "no alert went out");
    assert_eq!(needs_input_entry(&manager), None);
}

#[tokio::test]
async fn an_older_prompt_published_after_a_newer_one_raises_nothing() {
    let (manager, mut queued, (identity, run), mut delivered) = agent_with_input().await;
    let older = commit_only(&manager, agent_frame("Allow edit?", "agent", true)).await;
    manager.send_keys("agent", vec!["y".into()], true).await;
    let answer = queued.try_recv().unwrap();
    // A subscription clears the latch without answering; the agent rings again.
    manager.clear_bell("agent").await;
    let newer = commit_only(&manager, agent_frame("Allow write?", "agent", true)).await;
    manager.publish_frame_effects("agent", newer).await;
    let alert = needs_input_entry(&manager).unwrap();

    manager.publish_frame_effects("agent", older).await;
    assert_eq!(
        needs_input_entry(&manager),
        Some(alert),
        "the newer alert stays"
    );
    // Input typed for the older prompt leaves the newer one waiting.
    manager
        .dispatch_queued_input("agent", &identity, run, answer)
        .await;
    delivered.try_recv().unwrap();
    assert_eq!(needs_input_entry(&manager), Some(alert));
    assert!(manager.bell_for_test("agent").await);
}

#[tokio::test]
async fn input_for_a_restored_alert_leaves_a_fresh_prompt_and_its_latch() {
    use crate::application::notifications::{NotificationDraft, NotificationKind};
    let (manager, mut queued, (identity, run), mut delivered) = agent_with_input().await;
    // An alert restored from before a restart: no prompt of this row raised it.
    let restored = manager
        .notifications()
        .raise(
            &crate::config::NotificationSettings::default(),
            NotificationDraft {
                kind: NotificationKind::NeedsInput,
                session: "agent".into(),
                title: "agent needs input".into(),
                body: String::new(),
                task_id: String::new(),
                decision: None,
            },
        )
        .unwrap();
    manager.send_keys("agent", vec!["y".into()], true).await;
    let answer = queued.try_recv().unwrap();
    assert!(
        answer.prompt.is_some(),
        "the restored alert has a prompt ID"
    );

    // A fresh prompt commits before that input is delivered.
    let fresh = commit_only(&manager, agent_frame("Allow write?", "agent", true)).await;
    manager
        .dispatch_queued_input("agent", &identity, run, answer)
        .await;
    delivered.try_recv().unwrap();
    assert_eq!(
        needs_input_entry(&manager),
        None,
        "the restored alert resolved"
    );
    assert!(
        manager.bell_for_test("agent").await,
        "the fresh prompt keeps its latch"
    );

    manager.publish_frame_effects("agent", fresh).await;
    let alert = needs_input_entry(&manager).unwrap();
    assert_ne!(alert, restored);
    // Its latch holds: a repeated bell raises no second alert.
    manager
        .apply_frame("agent", agent_frame("Allow write? ", "agent", true))
        .await;
    assert_eq!(needs_input_entry(&manager), Some(alert));
}

#[tokio::test]
async fn an_os_only_prompt_leaves_the_older_inbox_alert_tracked() {
    let (manager, mut queued, (identity, run), mut delivered) = agent_with_input().await;
    manager
        .apply_frame("agent", agent_frame("Allow edit?", "agent", true))
        .await;
    let older = needs_input_entry(&manager).unwrap();
    // Needs-input goes to the OS only; a subscription clears the latch; a fresh bell.
    manager
        .config_authority
        .write()
        .await
        .daemon
        .notifications
        .needs_input
        .in_app = false;
    manager.clear_bell("agent").await;
    let fresh = commit_only(&manager, agent_frame("Allow write?", "agent", true)).await;
    manager.send_keys("agent", vec!["y".into()], true).await;
    let answer = queued.try_recv().unwrap();
    manager.publish_frame_effects("agent", fresh).await;
    assert_eq!(
        needs_input_entry(&manager),
        Some(older),
        "an OS notice is transient"
    );

    // The answer to the newest prompt answers the older alert too, and frees the latch.
    manager
        .dispatch_queued_input("agent", &identity, run, answer)
        .await;
    delivered.try_recv().unwrap();
    assert_eq!(needs_input_entry(&manager), None);
    assert!(!manager.bell_for_test("agent").await);
}

#[tokio::test]
async fn host_shell_input_leaves_its_bell_latch_alone() {
    let manager = crate::session::test_manager(Config::default());
    let (tx, mut queued) = tokio::sync::mpsc::unbounded_channel();
    let mut live = Live::new(SessionCfg::named("shell"));
    live.role = SessionRole::HostShell;
    live.input.sender = Some(tx);
    manager.live.write().await.insert("shell".into(), live);
    let (sink, mut delivered) = tokio::sync::mpsc::unbounded_channel();
    *manager.input_sink.lock().unwrap() = Some(sink);
    manager
        .apply_frame("shell", agent_frame("$ make", "shell", true))
        .await;
    assert!(manager.bell_for_test("shell").await);
    let (identity, run) = {
        let live = manager.live.read().await;
        (live["shell"].cfg.state_id.clone(), live["shell"].run_id)
    };

    manager.send_keys("shell", vec!["ls".into()], true).await;
    let typed = queued.try_recv().unwrap();
    assert_eq!(typed.prompt, None, "a shell bell is no prompt");
    manager
        .dispatch_queued_input("shell", &identity, run, typed)
        .await;
    delivered.try_recv().unwrap();
    assert!(manager.bell_for_test("shell").await, "the bell mark stays");
}
