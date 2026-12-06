use super::super::lifecycle::stop::{DetachCause, ReaderDisposition, reset_process_state};
use super::*;
use crate::session::{AgentLifetime, SessionRole};
use std::io::Write;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;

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
async fn control_reader_splits_lines_and_trims_network_endings() {
    let (reader, mut writer) = UnixStream::pair().unwrap();
    let file = std::fs::File::from(OwnedFd::from(reader));
    let mut lines = spawn_control_reader(file);

    writer.write_all(b"first\r\nsecond\nlast").unwrap();
    drop(writer);

    assert_eq!(lines.recv().await.as_deref(), Some(b"first".as_slice()));
    assert_eq!(lines.recv().await.as_deref(), Some(b"second".as_slice()));
    assert_eq!(lines.recv().await.as_deref(), Some(b"last".as_slice()));
    assert_eq!(lines.recv().await, None);
}

#[tokio::test]
async fn control_line_receiver_reassembles_chunk_boundaries() {
    let (tx, rx) = mpsc::channel(4);
    let mut lines = ControlLineReceiver::new(rx);
    tx.send(b"first\r".to_vec()).await.unwrap();
    tx.send(b"\nsecond\nlast".to_vec()).await.unwrap();
    drop(tx);

    assert_eq!(lines.recv().await.as_deref(), Some(b"first".as_slice()));
    assert_eq!(lines.recv().await.as_deref(), Some(b"second".as_slice()));
    assert_eq!(lines.recv().await.as_deref(), Some(b"last".as_slice()));
    assert_eq!(lines.recv().await, None);
}

#[test]
fn bounded_control_sender_exits_when_receiver_is_cancelled() {
    let (tx, rx) = mpsc::channel(1);
    tx.try_send(vec![1]).unwrap();
    let sender = std::thread::spawn(move || tx.blocking_send(vec![2]).is_err());
    drop(rx);
    assert!(sender.join().unwrap());
}

#[tokio::test]
async fn control_line_receiver_preserves_dense_lines_and_unterminated_tail() {
    let (tx, rx) = mpsc::channel(1);
    let mut lines = ControlLineReceiver::new(rx);
    let mut chunk = Vec::new();
    for index in 0..512 {
        chunk.extend_from_slice(format!("%output %1 {index}\r\n").as_bytes());
    }
    chunk.extend_from_slice(b"tail\r");
    tx.send(chunk).await.unwrap();
    drop(tx);

    for index in 0..512 {
        assert_eq!(
            lines.recv().await.unwrap(),
            format!("%output %1 {index}").as_bytes()
        );
    }
    assert_eq!(lines.recv().await.as_deref(), Some(b"tail".as_slice()));
    assert_eq!(lines.recv().await, None);
    assert_eq!(lines.recv().await, None);
}

#[tokio::test]
async fn control_line_receiver_resumes_compacted_partial_line_after_cancellation() {
    let (tx, rx) = mpsc::channel(1);
    let mut lines = ControlLineReceiver::new(rx);
    tx.send(b"first\npartial\r".to_vec()).await.unwrap();
    assert_eq!(lines.recv().await.as_deref(), Some(b"first".as_slice()));

    // Poll recv through compaction until it awaits the next chunk, then cancel it.
    tokio::select! {
        biased;
        line = lines.recv() => panic!("partial line returned before next chunk: {line:?}"),
        () = std::future::ready(()) => {}
    }
    assert_eq!(lines.pending, b"partial\r");
    assert_eq!(lines.searched, lines.pending.len());

    tx.send(b"\n\nlast\n".to_vec()).await.unwrap();
    drop(tx);
    assert_eq!(lines.recv().await.as_deref(), Some(b"partial".as_slice()));
    assert_eq!(lines.recv().await.as_deref(), Some(b"".as_slice()));
    assert_eq!(lines.recv().await.as_deref(), Some(b"last".as_slice()));
    assert_eq!(lines.recv().await, None);
}

#[tokio::test]
async fn control_line_receiver_releases_large_buffer_without_losing_following_lines() {
    let (tx, rx) = mpsc::channel(1);
    let mut lines = ControlLineReceiver::new(rx);
    let long_line = vec![b'x'; 3 * CONTROL_QUEUE_CHUNK_BYTES];
    let mut chunk = long_line.clone();
    chunk.extend_from_slice(b"\nnext\nfinal");
    tx.send(chunk).await.unwrap();
    drop(tx);

    assert_eq!(lines.recv().await.unwrap(), long_line);
    assert!(lines.pending.capacity() <= CONTROL_QUEUE_CHUNK_BYTES * 2);
    assert_eq!(lines.recv().await.as_deref(), Some(b"next".as_slice()));
    assert_eq!(lines.recv().await.as_deref(), Some(b"final".as_slice()));
    assert_eq!(lines.recv().await, None);
}

#[tokio::test]
async fn control_line_receiver_resumes_long_line_after_cancelled_recv() {
    let (tx, rx) = mpsc::channel(4);
    let mut lines = ControlLineReceiver::new(rx);
    let chunk = vec![b'x'; CONTROL_QUEUE_CHUNK_BYTES];
    for _ in 0..3 {
        tx.send(chunk.clone()).await.unwrap();
    }

    // Like the control loop's timer branch, cancel recv while a partial line is pending.
    tokio::time::timeout(Duration::from_millis(10), lines.recv())
        .await
        .unwrap_err();
    assert_eq!(lines.pending.len(), 3 * CONTROL_QUEUE_CHUNK_BYTES);
    assert_eq!(lines.searched, lines.pending.len());

    tx.send(b"\r\nnext\nfinal\r".to_vec()).await.unwrap();
    drop(tx);
    assert_eq!(
        lines.recv().await.unwrap(),
        vec![b'x'; 3 * CONTROL_QUEUE_CHUNK_BYTES]
    );
    assert_eq!(lines.recv().await.as_deref(), Some(b"next".as_slice()));
    assert_eq!(lines.recv().await.as_deref(), Some(b"final".as_slice()));
    assert_eq!(lines.recv().await, None);
    assert_eq!(lines.recv().await, None);
}

#[tokio::test]
async fn control_attach_wait_returns_initial_output_after_success() {
    let (tx, rx) = mpsc::channel(4);
    let mut rx = ControlLineReceiver::new(rx);
    tx.send(b"%begin 1 2 0\n".to_vec()).await.unwrap();
    tx.send(b"%output %0 hello\n".to_vec()).await.unwrap();
    tx.send(b"%end 1 2 0\n".to_vec()).await.unwrap();

    let pending = wait_for_control_attach(&mut rx).await.unwrap();
    assert_eq!(
        pending,
        vec![b"%begin 1 2 0".to_vec(), b"%output %0 hello".to_vec()]
    );
}

#[tokio::test]
async fn control_attach_wait_reports_tmux_error_detail() {
    let (tx, rx) = mpsc::channel(4);
    let mut rx = ControlLineReceiver::new(rx);
    tx.send(b"%begin 1 2 0\n".to_vec()).await.unwrap();
    tx.send(b"can't find session: missing\n".to_vec())
        .await
        .unwrap();
    tx.send(b"%error 1 2 0\n".to_vec()).await.unwrap();

    let error = wait_for_control_attach(&mut rx).await.unwrap_err();
    assert_eq!(error.to_string(), "can't find session: missing");
}

async fn fenced(lines: &[&[u8]], pending: &[&[u8]]) -> (FencedSnapshot, ControlLineReceiver) {
    let (tx, rx) = mpsc::channel(lines.len().max(1));
    let mut rx = ControlLineReceiver::new(rx);
    for line in lines {
        tx.send([*line, b"\n"].concat()).await.unwrap();
    }
    drop(tx);
    let pending = pending.iter().map(|line| line.to_vec()).collect();
    (fence_snapshot(&mut rx, pending).await.unwrap(), rx)
}

#[tokio::test]
async fn attach_snapshot_drops_output_it_contains_and_leaves_later_output_queued() {
    let (snapshot, mut rx) = fenced(
        &[
            b"%output %0 covered",
            b"capture-pane -p -e ; display-message -p",
            b"%begin 1 7 1",
            b"history",
            b"%end 1 6 1",
            b"",
            b"%end 1 7 1",
            b"%begin 1 8 1",
            b"1 3 1 0 0 0 0 0 0 title",
            b"%end 1 8 1",
            b"%output %0 after",
        ],
        &[b"%begin 1 2 0", b"%output %0 handshake"],
    )
    .await;
    let screen = snapshot.screen.expect("the rows reply seeds the mirror");
    assert_eq!(screen.lines, ["history", "%end 1 6 1", ""]);
    assert_eq!(
        (screen.cx, screen.cy, screen.title.as_str()),
        (3, 1, "title")
    );
    assert!(screen.bracketed_paste);
    assert_eq!(
        snapshot.pending,
        [
            b"%begin 1 2 0".to_vec(),
            b"capture-pane -p -e ; display-message -p".to_vec()
        ]
    );
    assert_eq!(rx.recv().await.unwrap(), b"%output %0 after");
}

#[tokio::test]
async fn failed_attach_snapshot_replays_every_buffered_record() {
    let (snapshot, _) = fenced(
        &[
            b"%output %0 before",
            b"%begin 1 7 1",
            b"can't find pane",
            b"%error 1 7 1",
            b"%begin 1 8 1",
            b"%error 1 8 1",
        ],
        &[b"%output %0 handshake"],
    )
    .await;
    assert!(snapshot.screen.is_none());
    assert_eq!(
        snapshot.pending,
        [
            b"%output %0 handshake".to_vec(),
            b"%output %0 before".to_vec()
        ]
    );

    let (snapshot, _) = fenced(&[b"%output %0 last", b"%exit"], &[]).await;
    assert!(snapshot.screen.is_none());
    assert_eq!(
        snapshot.pending,
        [b"%output %0 last".to_vec(), b"%exit".to_vec()]
    );
}

#[tokio::test]
async fn stale_reader_cannot_mark_a_replacement_down() {
    let manager = crate::session::test_manager(Config::default());
    let current = Arc::new(());
    let stale = Arc::new(());
    let mut live = Live::new(
        SessionCfg {
            name: "agent".into(),
            ..Default::default()
        },
        TitleCapture::default(),
    );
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
    let mut live = Live::new(
        SessionCfg {
            name: "agent".into(),
            ..Default::default()
        },
        TitleCapture::default(),
    );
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
    manager.live.write().await.insert(
        "agent".into(),
        Live::new(
            SessionCfg {
                name: "agent".into(),
                ..Default::default()
            },
            TitleCapture::default(),
        ),
    );
    let mut events = manager.application.subscribe();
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

#[tokio::test]
async fn metadata_only_frame_updates_the_screen_and_emits_no_content_change() {
    let manager = crate::session::test_manager(Config::default());
    manager.live.write().await.insert(
        "agent".into(),
        Live::new(
            SessionCfg {
                name: "agent".into(),
                ..Default::default()
            },
            TitleCapture::default(),
        ),
    );
    let mut events = manager.application.subscribe();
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
    assert!(
        matches!(events.try_recv(), Ok(event) if matches!(event.event(), Event::Sessions { .. }))
    );
    assert!(events.try_recv().is_err());
}

fn title_push_interval_passed(manager: &SessionRuntime) {
    let now = tokio::time::Instant::now();
    let interval = crate::session::title_pushes::TITLE_PUSH_INTERVAL;
    manager
        .title_pushes
        .published(now.checked_sub(interval).unwrap_or(now));
}

#[tokio::test]
async fn title_animation_announces_sessions_only_when_the_listed_title_changes() {
    use crate::session::title_pushes::TITLE_PUSH_INTERVAL;
    for (label, announced) in [(None, true), (Some("Named"), false)] {
        let manager = crate::session::test_manager(Config::default());
        manager.live.write().await.insert(
            "agent".into(),
            Live::new(
                SessionCfg {
                    name: "agent".into(),
                    label: label.map(str::to_owned),
                    ..Default::default()
                },
                TitleCapture::default(),
            ),
        );
        let mut events = manager.application.subscribe();
        let frame = |title: &str| Frame {
            title: title.into(),
            ..test_frame("same", 7)
        };
        let lists = |events: &mut tokio::sync::broadcast::Receiver<_>| {
            std::iter::from_fn(|| events.try_recv().ok())
                .filter(|event: &std::sync::Arc<crate::application::EventMessage>| {
                    matches!(event.event(), Event::Sessions { .. })
                })
                .count()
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
        assert_eq!(lists(&mut events) > 0, announced, "label {label:?}");

        for step in 0..20 {
            let spinner = ["⠸ Working", "⠼ Working"][step % 2];
            manager.apply_frame("agent", frame(spinner)).await;
        }
        assert_eq!(lists(&mut events), 0, "label {label:?}");
        assert_eq!(
            manager
                .title_pushes
                .take_due(tokio::time::Instant::now() + TITLE_PUSH_INTERVAL),
            announced,
            "label {label:?}"
        );
    }
}

#[tokio::test]
async fn cursor_only_frame_does_not_keep_a_quiet_session_working() {
    let manager = crate::session::test_manager(Config::default());
    manager.live.write().await.insert(
        "agent".into(),
        Live::new(
            SessionCfg {
                name: "agent".into(),
                ..Default::default()
            },
            TitleCapture::default(),
        ),
    );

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
    let mut live = Live::new(
        SessionCfg {
            name: "agent".into(),
            ..Default::default()
        },
        TitleCapture::default(),
    );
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
    manager.live.write().await.insert(
        "agent".into(),
        Live::new(
            SessionCfg {
                name: "agent".into(),
                ..Default::default()
            },
            TitleCapture::default(),
        ),
    );
    let mut events = manager.application.subscribe();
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
    let mut live = Live::new(
        SessionCfg {
            name: "agent".into(),
            ..Default::default()
        },
        TitleCapture::default(),
    );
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
    manager.live.write().await.insert(
        "agent".into(),
        Live::new(
            SessionCfg {
                name: "agent".into(),
                ..Default::default()
            },
            TitleCapture::default(),
        ),
    );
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
    let mut live = Live::new(
        SessionCfg {
            name: "agent".into(),
            ..Default::default()
        },
        TitleCapture::default(),
    );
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
    manager.live.write().await.insert(
        "agent".into(),
        Live::new(
            SessionCfg {
                name: "agent".into(),
                ..Default::default()
            },
            TitleCapture::default(),
        ),
    );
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
    let mut live = Live::new(
        SessionCfg {
            name: "agent".into(),
            ..Default::default()
        },
        TitleCapture::default(),
    );
    live.role = SessionRole::Agent(AgentLifetime::Temporary);
    manager.live.write().await.insert("agent".into(), live);
    manager.apply_frame("agent", test_frame("old", 1)).await;
    let mut events = manager.application.subscribe();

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
    let mut live = Live::new(
        SessionCfg {
            name: "agent".into(),
            ..Default::default()
        },
        TitleCapture::default(),
    );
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
async fn control_read_failures_reach_the_attach_boundary() {
    let root = std::env::temp_dir();
    let master = std::fs::File::open(root).unwrap(); // Reading a directory fails with EISDIR.
    let mut receiver = spawn_control_reader(master);
    let error = wait_for_control_attach(&mut receiver).await.unwrap_err();
    assert!(error.downcast_ref::<std::io::Error>().is_some());
}

#[tokio::test]
async fn resize_during_a_render_keeps_frame_rows_and_the_bell() {
    let manager = crate::session::test_manager(Config::default());
    let emu = Arc::new(Mutex::new(SessionEmu::new(80, 24)));
    let mut row = Live::new(
        SessionCfg {
            name: "agent".into(),
            ..Default::default()
        },
        TitleCapture::default(),
    );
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
    let mut row = Live::new(
        SessionCfg {
            name: "agent".into(),
            ..Default::default()
        },
        TitleCapture::default(),
    );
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
    let mut row = Live::new(
        SessionCfg {
            name: "agent".into(),
            ..Default::default()
        },
        TitleCapture::default(),
    );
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
        let mut row = Live::new(
            SessionCfg {
                name: "agent".into(),
                ..Default::default()
            },
            TitleCapture::default(),
        );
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
                SessionCfg {
                    name: "agent".into(),
                    ..Default::default()
                }
            };
            let mut replacement = Live::new(cfg, TitleCapture::default());
            replacement.capture.emu = Some(Arc::new(Mutex::new(SessionEmu::new(80, 24))));
            live.insert("agent".into(), replacement);
        }
        release.notify_one();
        capture.await;
        assert!(manager.screen("agent").await.is_none());
        assert_eq!(manager.live.read().await["agent"].state, State::Down);
    }
}
