use super::*;

#[tokio::test]
async fn queued_gaps_preserve_order_release_lifecycle_and_reject_replaced_runs() {
    for replace in [false, true] {
        let (manager, rx) = queued_manager().await;
        let (sink, mut delivered) = mpsc::unbounded_channel();
        *manager.input_sink.lock().unwrap() = Some(sink);
        let (identity, run) = {
            let live = manager.live.read().await;
            (live["target"].cfg.state_id.clone(), live["target"].run_id)
        };
        for command in [
            Input::Bytes(b"first".to_vec()),
            Input::Bytes(b" second".to_vec()),
            Input::Gap(Duration::from_millis(30)),
            Input::Keys {
                keys: vec!["Enter".into()],
                literal: false,
            },
        ] {
            manager.queue_input("target", command).await;
        }
        let consumer =
            SessionRuntime::run_input(Arc::downgrade(&manager), "target".into(), identity, run, rx);
        tokio::pin!(consumer);
        assert!(futures::poll!(consumer.as_mut()).is_pending());
        assert!(
            matches!(delivered.try_recv().unwrap(), Input::Bytes(bytes) if bytes == b"first second")
        );
        assert!(delivered.try_recv().is_err(), "Enter overtook the gap");
        let terminal = manager
            .terminal_boundary("target")
            .try_write_owned()
            .expect("gap held lifecycle lock");
        if replace {
            manager.live.write().await.get_mut("target").unwrap().run_id += 1;
        }
        drop(terminal);
        if replace {
            tokio::time::timeout(Duration::from_secs(20), consumer)
                .await
                .unwrap();
            assert!(
                delivered.try_recv().is_err(),
                "replacement received old Enter"
            );
        } else {
            let observe = async {
                assert!(
                    matches!(delivered.recv().await.unwrap(), Input::Keys { keys, literal: false } if keys == ["Enter"])
                );
                manager
                    .live
                    .write()
                    .await
                    .get_mut("target")
                    .unwrap()
                    .input
                    .sender = None;
            };
            tokio::time::timeout(Duration::from_secs(20), async {
                tokio::join!(consumer, observe);
            })
            .await
            .unwrap();
            assert!(delivered.try_recv().is_err());
        }
    }
}

#[tokio::test]
async fn queued_paste_reaches_real_tmux_without_submitting_until_enter() {
    let socket = crate::test_support::TmuxSocket::new();
    let root = crate::test_support::fixture("queued-paste");
    let manager = crate::session::test_manager_with_socket(Config::default(), socket.path.clone());
    manager.tmux.spawn("target", root.to_str().unwrap(), 80, 24,
        &["/bin/sh".into(), "-c".into(), "stty -echo; touch ready; IFS= read -r line; printf '%s' \"$line\" > received; sleep 60".into()], true).await.unwrap();
    tokio::time::timeout(Duration::from_secs(20), async {
        while !root.join("ready").exists() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let mut row = Live::new(SessionCfg::named("target"));
    row.state = State::Working;
    let identity = row.cfg.state_id.clone();
    let (tx, mut rx) = mpsc::unbounded_channel();
    row.input.sender = Some(tx);
    manager.live.write().await.insert("target".into(), row);
    manager
        .queue_paste("target", "paste λ literal $HOME".as_bytes().to_vec())
        .await;
    assert!(
        manager
            .dispatch_queued_input("target", &identity, 0, rx.recv().await.unwrap())
            .await
    );
    assert!(
        !root.join("received").exists(),
        "paste submitted without Enter"
    );
    manager
        .send_keys("target", vec!["Enter".into()], false)
        .await;
    assert!(
        manager
            .dispatch_queued_input("target", &identity, 0, rx.recv().await.unwrap())
            .await
    );
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if std::fs::read(root.join("received"))
                .is_ok_and(|bytes| bytes == "paste λ literal $HOME".as_bytes())
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("queued paste did not reach the pane intact");
}

#[tokio::test]
async fn host_refresh_preserves_queued_input() {
    let cfg = Config {
        host_terminals: vec![crate::config::HostTerminalCfg {
            name: "shell".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let manager = crate::session::test_manager(cfg.clone());
    manager.upsert_host_terminals(&cfg).await;
    let (sink, mut delivered) = mpsc::unbounded_channel();
    *manager.input_sink.lock().unwrap() = Some(sink);
    let (tx, rx) = mpsc::unbounded_channel();
    let (identity, run) = {
        let mut rows = manager.live.write().await;
        let row = rows.get_mut("shell").unwrap();
        row.input.sender = Some(tx.clone());
        (row.cfg.state_id.clone(), row.run_id)
    };
    manager.upsert_host_terminals(&cfg).await;
    tx.send(QueuedInput::new(Input::Bytes(b"must arrive".to_vec())))
        .unwrap();
    let consumer =
        SessionRuntime::run_input(Arc::downgrade(&manager), "shell".into(), identity, run, rx);
    tokio::pin!(consumer);
    // A valid queue dispatches the bytes and then waits for more input.
    assert!(futures::poll!(consumer.as_mut()).is_pending());
    assert!(matches!(delivered.try_recv(), Ok(Input::Bytes(bytes)) if bytes == b"must arrive"));
}

async fn queued_manager() -> (Arc<SessionRuntime>, mpsc::UnboundedReceiver<QueuedInput>) {
    let manager = crate::session::test_manager_with_socket(
        Config::default(),
        format!("slopd-input-{}", uuid::Uuid::new_v4()),
    );
    let (tx, rx) = mpsc::unbounded_channel();
    let mut live = Live::new(SessionCfg::named("target"));
    live.input.sender = Some(tx);
    manager.live.write().await.insert("target".into(), live);
    (manager, rx)
}

#[tokio::test]
async fn paste_queues_for_a_live_session_without_listing_tmux_sessions() {
    let (manager, mut rx) = queued_manager().await;
    manager.live.write().await.get_mut("target").unwrap().state = State::Working;

    manager.paste("target", "hello λ").await.unwrap();

    assert!(
        matches!(rx.try_recv().unwrap().command, Input::Paste { bytes } if bytes == "hello λ".as_bytes())
    );
}

#[tokio::test]
async fn paste_queues_after_reader_attachment_before_first_frame() {
    let (manager, mut rx) = queued_manager().await;
    manager
        .live
        .write()
        .await
        .get_mut("target")
        .unwrap()
        .capture
        .reader_token = Some(Arc::new(()));

    manager.paste("target", "early").await.unwrap();

    assert!(matches!(rx.try_recv().unwrap().command, Input::Paste { bytes } if bytes == b"early"));
}

#[tokio::test]
async fn ordinary_enter_and_literal_keys_pass_through_without_injected_input() {
    let (manager, mut rx) = queued_manager().await;
    for literal in [false, true] {
        let keys = vec!["Left".into(), "Enter".into(), "Right".into()];
        manager.send_keys("target", keys.clone(), literal).await;
        assert!(
            matches!(rx.try_recv().unwrap().command, Input::Keys { keys: actual, literal: mode }
            if actual == keys && mode == literal)
        );
        assert!(rx.try_recv().is_err());
    }
}

#[tokio::test]
async fn mouse_input_requires_reporting_and_repeats_at_least_once() {
    let (manager, mut rx) = queued_manager().await;
    let emu = Arc::new(std::sync::Mutex::new(crate::emu::SessionEmu::new(80, 24)));
    manager
        .live
        .write()
        .await
        .get_mut("target")
        .unwrap()
        .capture
        .emu = Some(emu.clone());
    let event = || MouseInput {
        action: crate::emu::MouseAction::Press,
        button: 0,
        col: 3,
        row: 2,
    };
    manager.send_mouse("missing", event(), 1).await;
    manager.send_mouse("target", event(), 1).await;
    assert!(rx.try_recv().is_err());
    emu.lock().unwrap().feed(b"\x1b[?1000h\x1b[?1006h");
    for count in [0, 1, 3] {
        manager.send_mouse("target", event(), count).await;
        assert!(matches!(rx.try_recv().unwrap().command, Input::Bytes(bytes)
                if bytes == b"\x1b[<0;4;3M".repeat(usize::from(count.max(1)))));
    }
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn resize_asks_tmux_about_the_session_only_when_tmux_refuses() {
    let Some(root) = crate::test_support::isolated_with_env(|command, root| {
        command
            .env("PATH", root.join("bin"))
            .env("TMUX_TEST_LOG", root.join("commands"));
    }) else {
        return;
    };
    // tmux lists only `refusing`, which refuses every resize; `gone` has no tmux session.
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    crate::test_support::write_executable(
        &bin.join("tmux"),
        r#"#!/bin/sh
printf '%s\n' "$*" >> "$TMUX_TEST_LOG"
case "$*" in
*list-sessions*)
    if [ -e "$TMUX_TEST_LOG.unlistable" ]; then echo "server not responding" >&2; exit 1; fi
    printf 'refusing\n';;
*resize-window*refusing*) printf "can't resize" >&2; exit 1;;
*resize-window*gone*) printf "can't find window: gone" >&2; exit 1;;
esac
"#,
        0o700,
    );
    let log = root.join("commands");
    let (manager, _) = queued_manager().await;
    for name in ["refusing", "gone"] {
        manager
            .live
            .write()
            .await
            .insert(name.into(), Live::new(SessionCfg::named(name)));
    }
    let commands = || {
        let commands = std::fs::read_to_string(&log).unwrap_or_default();
        std::fs::write(&log, "").unwrap();
        commands
            .lines()
            .map(|line| {
                let words: Vec<_> = line.split_whitespace().collect();
                words[words.iter().position(|w| *w == "/dev/null").unwrap() + 1].to_owned()
            })
            .collect::<Vec<_>>()
    };
    let dimensions = async |name: &str| {
        let live = manager.live.read().await;
        (live[name].cols, live[name].rows)
    };

    // An accepted resize is one tmux round trip.
    manager.resize("target", 100, 30).await.unwrap();
    assert_eq!(commands(), ["resize-window"]);
    assert_eq!(dimensions("target").await, (100, 30));

    // A refusal for a listed session keeps the old dimensions for a retry.
    let before = dimensions("refusing").await;
    assert!(manager.resize("refusing", 100, 30).await.is_err());
    assert_eq!(commands(), ["resize-window", "list-sessions"]);
    assert_eq!(dimensions("refusing").await, before);

    // A failed listing does not confirm that the session is gone: a retry reaches tmux.
    let unlistable = root.join("commands.unlistable");
    std::fs::write(&unlistable, "").unwrap();
    for _ in 0..2 {
        assert!(manager.resize("refusing", 100, 30).await.is_err());
        assert_eq!(commands()[0], "resize-window");
        assert_eq!(dimensions("refusing").await, before);
    }
    std::fs::remove_file(&unlistable).unwrap();

    // A session tmux no longer runs still sizes its mirror.
    manager.resize("gone", 100, 30).await.unwrap();
    assert_eq!(commands(), ["resize-window", "list-sessions"]);
    assert_eq!(dimensions("gone").await, (100, 30));
}

#[tokio::test]
async fn stopped_session_resize_clamps_dimensions_and_updates_the_mirror() {
    use crate::shared::protocol::{
        TERMINAL_MAX_COLS, TERMINAL_MAX_ROWS, TERMINAL_MIN_COLS, TERMINAL_MIN_ROWS,
    };
    let (manager, _) = queued_manager().await;
    let emu = Arc::new(std::sync::Mutex::new(crate::emu::SessionEmu::new(80, 24)));
    manager
        .live
        .write()
        .await
        .get_mut("target")
        .unwrap()
        .capture
        .emu = Some(emu.clone());
    assert!(
        manager
            .resize("missing", 80, 24)
            .await
            .unwrap_err()
            .to_string()
            .contains("no such session")
    );
    for (cols, rows, expected) in [
        (0, 0, (TERMINAL_MIN_COLS, TERMINAL_MIN_ROWS)),
        (u16::MAX, u16::MAX, (TERMINAL_MAX_COLS, TERMINAL_MAX_ROWS)),
        (80, 24, (80, 24)),
        (81, 24, (81, 24)),
        (81, 25, (81, 25)),
    ] {
        manager.resize("target", cols, rows).await.unwrap();
        let live = manager.live.read().await;
        assert_eq!((live["target"].cols, live["target"].rows), expected);
        let frame = emu.lock().unwrap().render();
        assert_eq!(frame.lines.len(), usize::from(expected.1));
    }
    manager.resize("target", 80, 24).await.unwrap();
    assert!(
        manager
            .paste("target", "text")
            .await
            .unwrap_err()
            .to_string()
            .contains("not running")
    );
}

#[tokio::test]
async fn stale_input_queues_exit_without_draining_into_replacements() {
    for replaced_identity in [true, false] {
        let manager = crate::session::test_manager(Config::default());
        let (sink, mut received) = mpsc::unbounded_channel();
        *manager.input_sink.lock().unwrap() = Some(sink);
        let (tx, rx) = mpsc::unbounded_channel();
        let mut live = Live::new(SessionCfg::named("target"));
        let old_identity = live.cfg.state_id.clone();
        if replaced_identity {
            live.cfg.state_id = crate::storage_id::draft_identity();
        } else {
            live.run_id = 1;
        }
        live.input.sender = Some(tx.clone());
        manager.live.write().await.insert("target".into(), live);
        tx.send(QueuedInput::new(Input::Keys {
            keys: vec!["Enter".into()],
            literal: false,
        }))
        .unwrap();
        tokio::time::timeout(
            Duration::from_secs(20),
            SessionRuntime::run_input(
                Arc::downgrade(&manager),
                "target".into(),
                old_identity,
                0,
                rx,
            ),
        )
        .await
        .expect("stale queue kept consuming input");
        assert!(tx.is_closed());
        assert!(received.try_recv().is_err(), "stale input reached dispatch");
        let (identity, run) = {
            let live = manager.live.read().await;
            (live["target"].cfg.state_id.clone(), live["target"].run_id)
        };
        assert!(
            manager
                .dispatch_queued_input(
                    "target",
                    &identity,
                    run,
                    QueuedInput::new(Input::Bytes(b"current".to_vec())),
                )
                .await
        );
        assert!(matches!(received.try_recv().unwrap(), Input::Bytes(bytes) if bytes == b"current"));
    }
}

#[tokio::test]
async fn root_input_admission_and_delivery_continue_during_unrelated_worker_removal() {
    let (manager, mut queued) = queued_manager().await;
    let (sink, mut delivered) = mpsc::unbounded_channel();
    *manager.input_sink.lock().unwrap() = Some(sink);
    let (identity, run) = {
        let live = manager.live.read().await;
        (live["target"].cfg.state_id.clone(), live["target"].run_id)
    };
    // Hold the same boundaries as lifecycle work. Every iteration exercises
    // admission and delivery while the global writer is still active.
    for index in 0..100 {
        let _session = manager.session_boundary.write().await;
        let _worker = manager.terminal_boundary("worker").write_owned().await;
        let input = async {
            let _admission = manager.terminal_input_guard("target").await.unwrap();
            manager
                .send_keys("target", vec![index.to_string()], true)
                .await;
            drop(_admission);
            let item = queued.recv().await.unwrap();
            assert!(
                manager
                    .dispatch_queued_input("target", &identity, run, item)
                    .await
            );
            assert!(
                matches!(delivered.recv().await.unwrap(), Input::Keys { keys, literal: true }
                if keys == vec![index.to_string()])
            );
        };
        tokio::time::timeout(Duration::from_secs(20), input)
            .await
            .expect("unrelated lifecycle work blocked terminal input");
    }
}

#[tokio::test]
async fn successive_terminal_frames_continue_during_unrelated_lifecycle_work() {
    let (manager, _) = queued_manager().await;
    let _session = manager.session_boundary.write().await;
    let _worker = manager.terminal_boundary("worker").write_owned().await;
    let mut emu = crate::emu::SessionEmu::new(80, 24);
    let frames = async {
        emu.feed(b"first");
        manager.apply_frame("target", emu.render()).await;
        emu.feed(b"\r\nsecond");
        manager.apply_frame("target", emu.render()).await;
    };
    tokio::time::timeout(Duration::from_secs(20), frames)
        .await
        .expect("activity persistence blocked subsequent frames");
    assert_eq!(manager.live.read().await["target"].seq, 2);
}

#[tokio::test]
async fn target_lifecycle_blocks_input_and_rechecks_the_run_before_delivery() {
    let (manager, _) = queued_manager().await;
    let (sink, mut delivered) = mpsc::unbounded_channel();
    *manager.input_sink.lock().unwrap() = Some(sink);
    let identity = manager.live.read().await["target"].cfg.state_id.clone();
    let lifecycle = manager.terminal_boundary("target").write_owned().await;
    let admission = manager.terminal_input_guard("target");
    let dispatch = manager.dispatch_queued_input(
        "target",
        &identity,
        0,
        QueuedInput::new(Input::Bytes(vec![1])),
    );
    tokio::pin!(admission, dispatch);
    assert!(futures::poll!(admission.as_mut()).is_pending());
    assert!(futures::poll!(dispatch.as_mut()).is_pending());
    manager.live.write().await.get_mut("target").unwrap().run_id += 1;
    drop(lifecycle);
    drop(admission.await.unwrap());
    assert!(!dispatch.await);
    assert!(delivered.try_recv().is_err());
    assert!(manager.terminal_input_guard("missing").await.is_none());
}

// Explicit diagnostic: production batching and tmux dispatch, isolated from the
// user's server and desktop. No timing assertion: report capacity, not a flaky test.
#[tokio::test]
#[ignore = "isolated tmux throughput diagnostic"]
async fn benchmark_mixed_input_dispatch() {
    let socket_owner = crate::test_support::TmuxSocket::new();
    let output = tokio::process::Command::new("tmux")
        .args([
            "-S",
            &socket_owner.path,
            "-f",
            "/dev/null",
            "new-session",
            "-d",
            "-s",
            "sink",
            "stty raw -echo; cat >/dev/null",
        ])
        .output()
        .await
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let tmux = Tmux::new(&socket_owner.path);
    for label in ["mixed", "keys"] {
        let events: Vec<Input> = (0..600)
            .map(|index| {
                if label == "mixed" && index % 3 != 2 {
                    Input::Bytes(b"\x1b[<64;10;10M".to_vec())
                } else {
                    Input::Keys {
                        keys: vec!["Up".into()],
                        literal: false,
                    }
                }
            })
            .collect();
        // Give the batcher the entire workload at once: this is its best-case
        // command reduction, not a recreation of arrival/frame scheduling.
        let batch = merge_input(events.into_iter().map(QueuedInput::new).collect());
        let commands = batch.len();
        let start = std::time::Instant::now();
        for item in batch {
            // Use the production tmux operations, but propagate failures instead
            // of reporting rejected commands as successful throughput.
            match item.command {
                Input::Bytes(bytes) => tmux.send_bytes("sink", &bytes).await.unwrap(),
                Input::Keys { keys, literal } => {
                    tmux.send_keys("sink", &keys, literal).await.unwrap()
                }
                _ => panic!("diagnostic only creates bytes and keys"),
            }
        }
        println!(
            "input dispatch {label}: events=600 commands={commands} elapsed_ms={:.3} events_per_second={:.1}",
            start.elapsed().as_secs_f64() * 1000.0,
            600.0 / start.elapsed().as_secs_f64()
        );
    }
}

#[tokio::test]
async fn resizing_one_terminal_does_not_wait_for_another_terminals_redraw() {
    let (manager, _) = queued_manager().await;
    let background = manager.terminal_resize("worker").lock_owned().await;
    tokio::time::timeout(Duration::from_secs(20), manager.resize("target", 100, 30))
        .await
        .expect("foreground resize waited on a different terminal")
        .unwrap();
    let target = manager.terminal_resize("target").lock_owned().await;
    let resize = manager.resize("target", 90, 25);
    tokio::pin!(resize);
    assert!(futures::poll!(resize.as_mut()).is_pending());
    assert_eq!(manager.size_of("target").await, Some((100, 30)));
    drop(target);
    resize.await.unwrap();
    assert_eq!(manager.size_of("target").await, Some((90, 25)));
    drop(background);
}

/// Spawn a 120x34 tmux pane running a `sh` script as a live working session.
/// The script builder gets the socket's scratch directory, which is removed with the socket.
async fn nudge_target(
    script: impl FnOnce(&std::path::Path) -> String,
) -> (crate::test_support::TmuxSocket, Arc<SessionRuntime>) {
    let socket = crate::test_support::TmuxSocket::new();
    let script = script(std::path::Path::new(&socket.path).parent().unwrap());
    let manager = crate::session::test_manager_with_socket(Config::default(), socket.path.clone());
    let mut row = Live::new(SessionCfg::named("target"));
    row.state = State::Working;
    manager.live.write().await.insert("target".into(), row);
    manager
        .tmux
        .spawn(
            "target",
            "/tmp",
            120,
            34,
            &["sh".into(), "-c".into(), script],
            true,
        )
        .await
        .unwrap();
    (socket, manager)
}

#[tokio::test]
async fn redraw_restores_the_latest_size_before_a_same_terminal_resize() {
    let (_socket, manager) = nudge_target(|_| "printf '\\033[?1049h'; sleep 60".into()).await;
    tokio::time::timeout(Duration::from_secs(20), async {
        while manager.tmux.alternate_on("target").await != Some(true) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("pane never entered the alternate screen");
    let nudge = manager.nudge_redraw("target");
    tokio::pin!(nudge);
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            tokio::select! {
                () = nudge.as_mut() => panic!("nudge finished before its temporary resize was observed"),
                size = manager.tmux.size("target") => {
                    if size == Some((119, 34)) { break; }
                }
            }
        }
    }).await.unwrap();
    let resize = manager.resize("target", 100, 30);
    tokio::pin!(resize);
    assert!(futures::poll!(resize.as_mut()).is_pending());
    nudge.await;
    assert_eq!(manager.tmux.size("target").await, Some((120, 34)));
    resize.await.unwrap();
    assert_eq!(manager.tmux.size("target").await, Some((100, 30)));
}

#[tokio::test]
async fn redraw_leaves_inline_panes_unresized() {
    // Inline apps reprint on SIGWINCH and tmux keeps every old copy in scrollback.
    let (socket, manager) = nudge_target(|dir| {
        format!(
            "trap 'touch {}' WINCH; touch {}; while :; do sleep 0.02; done",
            dir.join("winched").display(),
            dir.join("ready").display()
        )
    })
    .await;
    let dir = std::path::Path::new(&socket.path).parent().unwrap();
    let (ready, winched) = (dir.join("ready"), dir.join("winched"));
    tokio::time::timeout(Duration::from_secs(20), async {
        while !ready.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("pane script never started");
    assert_eq!(manager.tmux.alternate_on("target").await, Some(false));
    manager.nudge_redraw("target").await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(
        !winched.exists(),
        "inline pane received SIGWINCH from a redraw nudge"
    );
    assert_eq!(manager.tmux.size("target").await, Some((120, 34)));
}

#[tokio::test]
#[ignore = "isolated 100-pane load diagnostic"]
async fn benchmark_terminal_load_contention() {
    let (manager, cfg, _socket) = terminal_load_fixture(100).await;
    let start = std::time::Instant::now();
    let redraw = manager.redraw_panes(None);
    tokio::pin!(redraw);
    assert!(futures::poll!(redraw.as_mut()).is_pending());
    let resize = async {
        let start = std::time::Instant::now();
        manager.resize("pane000", 100, 30).await.unwrap();
        start.elapsed()
    };
    let ((), resize_elapsed) = tokio::join!(redraw, resize);
    println!(
        "panes=100 redraw_ms={:.1} foreground_resize_ms={:.1}",
        start.elapsed().as_secs_f64() * 1000.0,
        resize_elapsed.as_secs_f64() * 1000.0
    );
    for iteration in 0..3 {
        let start = std::time::Instant::now();
        manager
            .session_operation(manager.adopt_orphans(&cfg))
            .await
            .unwrap();
        println!(
            "known_workers=100 adoption_pass={} elapsed_ms={:.1}",
            iteration + 1,
            start.elapsed().as_secs_f64() * 1000.0
        );
    }
}

// Setup stays outside timed work and owns the socket through every measurement.
async fn terminal_load_fixture(
    count: usize,
) -> (Arc<SessionRuntime>, Config, crate::test_support::TmuxSocket) {
    let socket = crate::test_support::TmuxSocket::new();
    let mut sessions = Vec::new();
    for index in 0..count {
        let session = SessionCfg {
            name: format!("pane{index:03}"),
            worker: true,
            parent: "parent".into(),
            task_id: format!("task{index}"),
            ..Default::default()
        };
        let output = tokio::process::Command::new("tmux")
            .args([
                "-S",
                &socket.path,
                "-f",
                "/dev/null",
                "new-session",
                "-d",
                "-s",
                &session.name,
                "sleep 120",
                ";",
                "set-option",
                "-t",
                &session.name,
                "@slopworld_worker",
                "1",
                ";",
                "set-option",
                "-t",
                &session.name,
                "@slopworld_worker_parent",
                "parent",
                ";",
                "set-option",
                "-t",
                &session.name,
                "@slopworld_worker_task",
                &session.task_id,
                ";",
                "set-option",
                "-t",
                &session.name,
                "@slopworld_worker_durable",
                "1",
                ";",
                "set-option",
                "-t",
                &session.name,
                "@slopworld_worker_state",
                &session.state_id,
                ";",
                "set-option",
                "-t",
                &session.name,
                "@slopworld-worker-project",
                "project",
                ";",
                "set-option",
                "-t",
                &session.name,
                "@slopworld-worker-worktree",
                "main",
            ])
            .output()
            .await
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        sessions.push(session);
    }
    let cfg = Config {
        sessions: sessions.clone(),
        ..Default::default()
    };
    let manager = crate::session::test_manager_with_socket(cfg.clone(), socket.path.clone());
    for session in sessions {
        let name = session.name.clone();
        let mut row = Live::new(session);
        row.state = State::Working;
        row.capture.emu = Some(Arc::new(std::sync::Mutex::new(
            crate::emu::SessionEmu::new(120, 34),
        )));
        manager.live.write().await.insert(name, row);
    }
    (manager, cfg, socket)
}

#[tokio::test]
async fn quiet_resize_publishes_width_and_height_without_new_output() {
    let (manager, _) = queued_manager().await;
    let emu = Arc::new(std::sync::Mutex::new(crate::emu::SessionEmu::new(80, 24)));
    {
        let mut live = manager.live.write().await;
        let row = live.get_mut("target").unwrap();
        row.state = State::Idle;
        row.capture.emu = Some(emu.clone());
    }
    manager.render_and_broadcast("target", &emu).await;
    let mut events = manager.application.subscribe();
    // Frames stream only to panes a client watches.
    let _watch = manager.watching("target");
    let initial = manager.screen("target").await.unwrap();
    for (cols, rows) in [(81, 24), (81, 25)] {
        manager.resize("target", cols, rows).await.unwrap();
        let screen = manager.screen("target").await.unwrap();
        assert_eq!((screen.cols, screen.rows), (cols, rows));
        assert!(screen.seq > initial.seq);
        assert!(matches!(
            events.try_recv().unwrap().event(),
            Event::Screen { .. }
        ));
    }
}

#[tokio::test]
async fn closed_input_consumer_is_replaced_and_new_input_is_delivered() {
    let (manager, old_receiver) = queued_manager().await;
    drop(old_receiver);
    let (sink, mut delivered) = mpsc::unbounded_channel();
    *manager.input_sink.lock().unwrap() = Some(sink);
    manager.queue_paste("target", b"recovered".to_vec()).await;
    let item = tokio::time::timeout(Duration::from_secs(20), delivered.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(item, Input::Paste { bytes } if bytes == b"recovered"));
    assert!(
        !manager.live.read().await["target"]
            .input
            .sender
            .as_ref()
            .unwrap()
            .is_closed()
    );
}

#[tokio::test]
async fn teardown_rejects_queued_input_even_when_run_identity_is_unchanged() {
    let (manager, _) = queued_manager().await;
    let (sink, mut delivered) = mpsc::unbounded_channel();
    *manager.input_sink.lock().unwrap() = Some(sink);
    let (identity, run) = {
        let mut rows = manager.live.write().await;
        let row = rows.get_mut("target").unwrap();
        row.input.sender = None;
        (row.cfg.state_id.clone(), row.run_id)
    };
    assert!(
        !manager
            .dispatch_queued_input(
                "target",
                &identity,
                run,
                QueuedInput::new(Input::Bytes(vec![1])),
            )
            .await
    );
    manager.live.write().await.remove("target");
    assert!(
        !manager
            .dispatch_queued_input(
                "target",
                &identity,
                run,
                QueuedInput::new(Input::Bytes(vec![2])),
            )
            .await
    );
    assert!(delivered.try_recv().is_err());
}

#[tokio::test]
async fn redraw_bursts_apply_final_geometry_and_restart_after_a_disappearing_pane() {
    let socket = crate::test_support::TmuxSocket::new();
    let manager = crate::session::test_manager_with_socket(Config::default(), socket.path.clone());
    for name in ["target", "removed"] {
        let mut row = Live::new(SessionCfg::named(name));
        row.state = State::Working;
        manager.live.write().await.insert(name.into(), row);
        manager
            .tmux
            .spawn(name, "/tmp", 120, 34, &["sleep".into(), "60".into()], true)
            .await
            .unwrap();
    }
    // Hold both per-pane boundaries until the first pass has selected its panes.
    let target = manager.terminal_boundary("target").write_owned().await;
    let removed = manager.terminal_boundary("removed").write_owned().await;
    manager.request_redraw(Some((90, 30)));
    tokio::time::timeout(Duration::from_secs(20), async {
        while manager.signals.redraw_nudge.available_permits() != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    manager.request_redraw(Some((100, 40)));
    manager.request_redraw(Some((110, 45)));
    manager.request_redraw(None);
    manager.live.write().await.remove("removed");
    manager.tmux.kill("removed").await.unwrap();
    drop(removed);
    drop(target);
    wait_for_redraw(&manager).await;
    assert_eq!(manager.size_of("target").await, Some((110, 45)));
    assert_eq!(manager.tmux.size("target").await, Some((110, 45)));
    assert!(manager.size_of("removed").await.is_none());
    manager.request_redraw(Some((95, 35)));
    wait_for_redraw(&manager).await;
    assert_eq!(manager.tmux.size("target").await, Some((95, 35)));
}

async fn wait_for_redraw(manager: &SessionRuntime) {
    tokio::time::timeout(Duration::from_secs(20), async {
        while manager.signals.redraw.lock().unwrap().is_running() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("redraw did not finish");
}

/// A durable agent whose next render (the resize) flips its state and persists activity.
async fn flipping_agent() -> Arc<SessionRuntime> {
    let manager = crate::session::test_manager_with_socket(
        Config::default(),
        format!("slopd-input-{}", uuid::Uuid::new_v4()),
    );
    let emu = Arc::new(Mutex::new(SessionEmu::new(80, 24)));
    emu.lock().unwrap().feed(b"agent output");
    let mut row = Live::new(SessionCfg::named("agent"));
    row.role = crate::session::SessionRole::Agent(crate::session::AgentLifetime::Durable);
    row.state = State::Idle;
    row.cols = 80;
    row.rows = 24;
    row.capture.emu = Some(emu.clone());
    manager.live.write().await.insert("agent".into(), row);
    manager.render_and_broadcast("agent", &emu).await;
    assert_eq!(manager.live.read().await["agent"].state, State::Idle);
    emu.lock().unwrap().feed(b" and more");
    manager
}

async fn queue_terminal_writer(
    manager: &SessionRuntime,
    name: &str,
) -> tokio::task::JoinHandle<()> {
    let boundary = manager.terminal_boundary(name);
    let writer = tokio::spawn({
        let boundary = boundary.clone();
        async move { drop(boundary.write_owned().await) }
    });
    tokio::time::timeout(Duration::from_secs(20), async {
        while boundary.try_read().is_ok() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("terminal writer never queued");
    writer
}

fn pause_frame_commit(
    manager: &SessionRuntime,
) -> (Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>) {
    let (reached, release) = crate::test_support::pause(&manager.frame_commit_pause);
    (reached, release)
}

#[tokio::test]
async fn root_resize_persisting_activity_does_not_deadlock_behind_a_queued_terminal_writer() {
    let Some(_root) = crate::test_support::isolated() else {
        return;
    };
    let manager = flipping_agent().await;
    let (reached, release) = pause_frame_commit(&manager);
    let guard = manager.terminal_input_guard("agent").await.unwrap();
    let writer = {
        let resize = guard.scope(manager.resize("agent", 100, 30));
        tokio::pin!(resize);
        tokio::select! {
            () = reached.notified() => {}
            result = resize.as_mut() => panic!("resize finished before rendering: {result:?}"),
        }
        let writer = queue_terminal_writer(&manager, "agent").await;
        release.notify_one();
        tokio::time::timeout(Duration::from_secs(20), resize)
            .await
            .expect("resize re-read the terminal boundary behind a queued writer")
            .unwrap();
        writer
    };
    assert_ne!(manager.live.read().await["agent"].state, State::Idle);
    drop(guard);
    tokio::time::timeout(Duration::from_secs(20), writer)
        .await
        .expect("terminal writer never acquired")
        .unwrap();
}

#[tokio::test]
async fn sidebar_redraw_persisting_activity_does_not_deadlock_behind_a_queued_terminal_writer() {
    let Some(_root) = crate::test_support::isolated() else {
        return;
    };
    let manager = flipping_agent().await;
    let (reached, release) = pause_frame_commit(&manager);
    manager.request_redraw(Some((100, 30)));
    tokio::time::timeout(Duration::from_secs(20), reached.notified())
        .await
        .expect("redraw never rendered");
    let writer = queue_terminal_writer(&manager, "agent").await;
    release.notify_one();
    tokio::time::timeout(Duration::from_secs(20), writer)
        .await
        .expect("redraw re-read the terminal boundary behind a queued writer")
        .unwrap();
    assert_ne!(manager.live.read().await["agent"].state, State::Idle);
}

#[tokio::test]
async fn root_input_fallback_dispatch_does_not_deadlock_behind_a_queued_terminal_writer() {
    let (manager, rx) = queued_manager().await;
    let (sink, mut delivered) = mpsc::unbounded_channel();
    *manager.input_sink.lock().unwrap() = Some(sink);
    let (identity, run) = {
        let live = manager.live.read().await;
        (live["target"].cfg.state_id.clone(), live["target"].run_id)
    };
    let guard = manager.terminal_input_guard("target").await.unwrap();
    let writer = queue_terminal_writer(&manager, "target").await;
    // A closed channel forces inline dispatch.
    drop(rx);
    let sent = tokio::time::timeout(
        Duration::from_secs(20),
        guard.scope(manager.dispatch_queued_input(
            "target",
            &identity,
            run,
            QueuedInput::new(Input::Bytes(b"x".to_vec())),
        )),
    )
    .await
    .expect("inline dispatch re-read the terminal boundary behind a queued writer");
    assert!(sent);
    assert!(matches!(delivered.try_recv().unwrap(), Input::Bytes(bytes) if bytes == b"x"));
    drop(guard);
    tokio::time::timeout(Duration::from_secs(20), writer)
        .await
        .expect("terminal writer never acquired")
        .unwrap();
}
