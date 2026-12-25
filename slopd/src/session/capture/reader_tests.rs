use super::*;

fn record(line: &[u8]) -> PaneEvent {
    PaneEvent::decode(line).expect("pane event")
}
use crate::session::{AgentLifetime, SessionRole};

#[tokio::test]
async fn due_output_reaches_the_screen_for_watched_and_unwatched_panes() {
    for watched in [false, true] {
        let manager = crate::session::test_manager(Config::default());
        let _watch = watched.then(|| manager.watching("agent"));
        let mut live = Live::new(SessionCfg::named("agent"));
        live.role = SessionRole::Agent(AgentLifetime::Temporary);
        manager.live.write().await.insert("agent".into(), live);
        let emu = Arc::new(Mutex::new(SessionEmu::new(80, 24)));
        manager
            .live
            .write()
            .await
            .get_mut("agent")
            .unwrap()
            .capture
            .emu = Some(emu.clone());
        let mut events = manager.application.subscribe();
        let mut schedule = DrawSchedule::default();
        assert!(matches!(
            feed_event(&emu, &record(b"%output %1 hello")),
            Fed::Output {
                redraw_clear: false,
                ..
            }
        ));
        let now = Instant::now();
        schedule.output(now, watched, false);
        let action = schedule.fire(now + FAST_TICK, watched);
        assert_eq!(action, TickAction::Render { clipboard: watched });
        manager.handle_control_tick("agent", &emu, action).await;

        assert!(manager.screen("agent").await.is_some());
        assert!(
            manager
                .screen("agent")
                .await
                .unwrap()
                .lines
                .iter()
                .any(|line| line.contains("hello"))
        );
        // The retained screen moves for every pane; only a watched pane streams the frame
        // into the shared event ring, which every socket would otherwise receive and drop.
        let streamed = std::iter::from_fn(|| events.try_recv().ok())
            .any(|event| matches!(event.event(), Event::Screen { .. }));
        assert_eq!(streamed, watched);
        assert!(!schedule.dirty);
        assert_eq!(schedule.deadline(), None);
    }
}

#[tokio::test]
async fn subscription_during_render_leaves_a_clean_tick_pending_for_each_reader() {
    let manager = crate::session::test_manager(Config::default());
    let mut live = Live::new(SessionCfg::named("agent"));
    live.role = SessionRole::Agent(AgentLifetime::Temporary);
    manager.live.write().await.insert("agent".into(), live);
    let emu = Arc::new(Mutex::new(SessionEmu::new(80, 24)));
    manager
        .live
        .write()
        .await
        .get_mut("agent")
        .unwrap()
        .capture
        .emu = Some(emu.clone());
    emu.lock().unwrap().feed(b"final output");
    let mut changes = manager.signals.watchers_changed.subscribe();
    let mut other_reader = manager.signals.watchers_changed.subscribe();
    let mut schedule = DrawSchedule::default();
    let now = Instant::now();
    schedule.output(now, false, false);
    let action = schedule.fire(now + FAST_TICK, false);
    assert_eq!(action, TickAction::Render { clipboard: false });

    let live_lock = manager.live.write().await;
    let mut tick = Box::pin(manager.handle_control_tick("agent", &emu, action));
    assert!(futures::poll!(tick.as_mut()).is_pending());
    // No receiver is waiting on changed() while frame publication is suspended.
    let watch = manager.watching("agent");
    drop(live_lock);
    tick.await;
    assert!(!schedule.dirty);
    assert_eq!(schedule.deadline(), None);

    // Both readers must retain the wake, even with no more terminal output.
    assert!(matches!(
        futures::poll!(Box::pin(changes.changed())),
        std::task::Poll::Ready(Ok(()))
    ));
    assert!(matches!(
        futures::poll!(Box::pin(other_reader.changed())),
        std::task::Poll::Ready(Ok(()))
    ));
    schedule.wake(Instant::now(), manager.watched("agent"));
    assert_eq!(
        schedule.fire(Instant::now(), manager.watched("agent")),
        TickAction::ClipboardOnly
    );

    drop(watch);
    assert!(matches!(
        futures::poll!(Box::pin(changes.changed())),
        std::task::Poll::Ready(Ok(()))
    ));
    assert!(!manager.watched("agent"));
}

#[test]
fn continuous_output_does_not_postpone_the_first_draw() {
    for watched in [false, true] {
        let now = Instant::now();
        let mut schedule = DrawSchedule::default();
        schedule.output(now, watched, false);
        for millis in 1..32 {
            schedule.output(now + Duration::from_millis(millis), watched, false);
            assert_eq!(schedule.deadline(), Some(now + FAST_TICK));
        }
    }
}

#[test]
fn output_after_a_clear_has_a_bounded_draw_deadline() {
    for repeated_clears in [false, true] {
        let now = Instant::now();
        let mut schedule = DrawSchedule::default();
        schedule.output(now, true, true);
        for millis in 1..=32 {
            let received = now + Duration::from_millis(millis);
            schedule.output(received, true, repeated_clears);
            schedule.wake(received, true);
            assert!(schedule.deadline().unwrap() <= now + REDRAW_LIMIT);
            assert_eq!(
                schedule.fire(received, true),
                if millis == 32 {
                    TickAction::Render { clipboard: true }
                } else {
                    TickAction::Idle
                }
            );
        }
        // Once published, ordinary output resumes the display cadence.
        let drawn = now + REDRAW_LIMIT;
        for millis in 1..=16 {
            schedule.output(drawn + Duration::from_millis(millis), true, false);
            assert_eq!(schedule.deadline(), Some(drawn + FAST_TICK));
        }
        assert_eq!(
            schedule.fire(drawn + FAST_TICK, true),
            TickAction::Render { clipboard: true }
        );
    }
}

#[test]
fn an_unwatched_redraw_returns_to_the_background_draw_cadence() {
    let now = Instant::now();
    let mut schedule = DrawSchedule::default();
    schedule.output(now, true, false);
    schedule.fire(now + FAST_TICK, true);
    let clear = now + Duration::from_millis(100);
    schedule.output(clear, true, true);
    schedule.output(clear + Duration::from_millis(8), true, false);
    schedule.wake(clear + Duration::from_millis(9), false);
    let due = now + FAST_TICK + SLOW_TICK;
    assert_eq!(
        schedule.fire(due, false),
        TickAction::Render { clipboard: false }
    );
    assert_eq!(schedule.redraw, RedrawState::Streaming);
    assert_eq!(schedule.deadline(), None);
}

#[tokio::test]
async fn queued_clear_reschedules_a_due_draw_until_replacement_settles() {
    let manager = crate::session::test_manager(Config::default());
    let _watch = manager.watching("agent");
    let emu = Mutex::new(SessionEmu::new(80, 24));
    let mut schedule = DrawSchedule::default();
    schedule.wake(Instant::now() - FAST_TICK, true);
    let (tx, rx) = mpsc::channel(1);
    tx.send(b"%output %1 \\033[H\\033[Jfirst row\n%output %1 \\015\\012partial".to_vec())
        .await
        .unwrap();
    let mut rx = PaneOutput::from_chunks(rx);
    assert!(
        manager
            .draw_control_output("agent", &emu, &mut rx, &mut schedule)
            .await
    );
    assert!(schedule.dirty);
    assert!(schedule.deadline().unwrap() > Instant::now());
    assert!(manager.screen("agent").await.is_none());

    // Cancelling the nonblocking receive retains a split control record.
    tx.send(b" row\n".to_vec()).await.unwrap();
    assert_eq!(
        rx.recv().await,
        Some(record(b"%output %1 \\015\\012partial row"))
    );
}

#[test]
fn control_reader_recognizes_a_pager_clear_split_across_output_records() {
    let emu = Mutex::new(SessionEmu::new(80, 24));
    assert!(matches!(
        feed_event(&emu, &record(b"%output %1 \\033[H\\033[")),
        Fed::Output {
            redraw_clear: false,
            ..
        }
    ));
    assert!(matches!(
        feed_event(&emu, &record(b"%output %1 Jfirst row")),
        Fed::Output {
            redraw_clear: true,
            ..
        }
    ));
    assert!(matches!(
        feed_event(&emu, &record(b"%output %1 second row")),
        Fed::Output {
            redraw_clear: false,
            ..
        }
    ));
}

#[test]
fn watched_output_uses_the_existing_draw_beat() {
    let now = Instant::now();
    let mut schedule = DrawSchedule::default();
    schedule.output(now, true, false);
    assert_eq!(schedule.deadline(), Some(now + FAST_TICK));
    assert_eq!(
        schedule.fire(now + FAST_TICK, true),
        TickAction::Render { clipboard: true }
    );

    // Output arriving near the next beat should not start a fresh 16 ms wait.
    let nearly_due = now + FAST_TICK + Duration::from_millis(14);
    schedule.output(nearly_due, true, false);
    assert_eq!(schedule.deadline(), Some(now + FAST_TICK * 2));
    assert_eq!(
        schedule.fire(now + FAST_TICK * 2, true),
        TickAction::Render { clipboard: true }
    );

    // A quiet pane is ready for an immediate capture without a recurring timer.
    let after_idle = now + Duration::from_millis(100);
    schedule.output(after_idle, true, false);
    assert_eq!(schedule.deadline(), Some(after_idle));
    assert_eq!(
        schedule.fire(after_idle, true),
        TickAction::Render { clipboard: true }
    );
    assert_eq!(schedule.deadline(), None);
}

#[test]
fn clean_reader_has_no_recurring_deadline() {
    let now = Instant::now();
    let mut schedule = DrawSchedule::default();
    assert_eq!(schedule.deadline(), None);

    schedule.output(now, false, false);
    assert_eq!(schedule.deadline(), Some(now + FAST_TICK));
    assert_eq!(
        schedule.fire(now + FAST_TICK, false),
        TickAction::Render { clipboard: false }
    );
    assert_eq!(schedule.deadline(), None);
}

#[test]
fn unwatched_output_keeps_the_render_limit_without_polling_clean_panes() {
    let now = Instant::now();
    let mut schedule = DrawSchedule::default();
    schedule.output(now, false, false);
    assert_eq!(
        schedule.fire(now + FAST_TICK, false),
        TickAction::Render { clipboard: false }
    );

    let next = now + Duration::from_millis(20);
    schedule.output(next, false, false);
    assert_eq!(schedule.deadline(), Some(now + FAST_TICK + SLOW_TICK));
    assert_eq!(
        schedule.fire(now + Duration::from_millis(100), false),
        TickAction::Idle
    );
    assert_eq!(schedule.deadline(), Some(now + FAST_TICK + SLOW_TICK));
    assert_eq!(
        schedule.fire(now + FAST_TICK + SLOW_TICK, false),
        TickAction::Render { clipboard: false }
    );
    assert_eq!(schedule.deadline(), None);
}

#[test]
fn a_new_subscription_wakes_dirty_or_pending_work() {
    let now = Instant::now();
    let mut schedule = DrawSchedule::default();
    schedule.wake(now, true);
    assert_eq!(schedule.fire(now, true), TickAction::ClipboardOnly);

    schedule.output(now, false, false);
    schedule.wake(now + Duration::from_millis(1), true);
    assert_eq!(schedule.deadline(), Some(now + Duration::from_millis(1)));
    assert_eq!(
        schedule.fire(now + Duration::from_millis(1), true),
        TickAction::Render { clipboard: true }
    );
}

#[test]
fn rendering_consumes_output_but_clipboard_wakes_do_not_advance_draw_time() {
    let now = Instant::now();
    let mut schedule = DrawSchedule::default();
    schedule.output(now, true, false);
    assert_eq!(
        schedule.fire(now + FAST_TICK, true),
        TickAction::Render { clipboard: true }
    );
    assert!(!schedule.dirty);
    schedule.wake(now + FAST_TICK + Duration::from_millis(1), true);
    assert_eq!(
        schedule.fire(now + FAST_TICK + Duration::from_millis(1), true),
        TickAction::ClipboardOnly
    );
    assert_eq!(schedule.last_drawn, Some(now + FAST_TICK));
    assert_eq!(schedule.deadline(), None);
    assert_eq!(schedule.fire(now + SLOW_TICK, false), TickAction::Idle);
}

#[test]
fn snapshot_seed_restores_primary_history_cursor_and_title() {
    let mut emu = SessionEmu::new(20, 2);
    seed_emulator(
        &mut emu,
        &crate::tmux::Screen {
            bracketed_paste: true,
            mouse: Default::default(),
            lines: vec!["history".into(), "first".into(), "second".into()],
            cx: 3,
            cy: 1,
            title: "restored title".into(),
            alt_screen: false,
            modes: Default::default(),
        },
        2,
    );
    let frame = emu.render();
    assert!(!frame.alt_screen);
    assert_eq!((frame.cx, frame.cy), (3, 1));
    assert_eq!(frame.title, "restored title");
    assert!(frame.lines.join("\n").contains("first"));
    assert!(frame.lines.join("\n").contains("second"));
    let crate::emu::ScrollSnapshot {
        grid,
        off: achieved,
        ..
    } = emu.scroll_snapshot(1);
    assert_eq!(achieved, 1);
    let history = crate::emu::serialize_grid_rows(&grid);
    assert!(history[0].contains("history"));
}

#[test]
fn snapshot_seed_leaves_no_row_colours_on_later_rows_or_the_pen() {
    // tmux ends a captured row with its colours still set and starts the next from default.
    let mut seeded = SessionEmu::new(20, 3);
    seed_emulator(
        &mut seeded,
        &crate::tmux::Screen {
            bracketed_paste: false,
            mouse: Default::default(),
            lines: vec![
                "\x1b[42mgreen".into(),
                "plain".into(),
                "\x1b[44mblue".into(),
            ],
            cx: 5,
            cy: 1,
            title: String::new(),
            alt_screen: false,
            modes: Default::default(),
        },
        3,
    );
    // An application that wrote with its default pen keeps writing without an SGR.
    seeded.feed(b"!");
    let mut direct = SessionEmu::new(20, 3);
    direct.feed(b"\x1b[42mgreen\x1b[0m\r\nplain!\r\n\x1b[44mblue\x1b[0m");
    assert_eq!(seeded.render().lines, direct.render().lines);
}

#[test]
fn snapshot_seed_restores_cursor_and_screen_modes() {
    use crate::tmux::{CursorShape, ScreenModes};
    let seeded = |modes: ScreenModes, cy: u16| {
        let mut emu = SessionEmu::new(20, 6);
        seed_emulator(
            &mut emu,
            &crate::tmux::Screen {
                bracketed_paste: false,
                mouse: Default::default(),
                lines: (0..6).map(|row| format!("row{row}")).collect(),
                cx: 4,
                cy,
                title: String::new(),
                alt_screen: false,
                modes,
            },
            6,
        );
        emu
    };

    // A hidden steady underline cursor stays hidden and keeps its shape.
    let mut emu = seeded(
        ScreenModes {
            cursor_visible: false,
            cursor_shape: Some(CursorShape::Underline),
            cursor_blinking: false,
            ..Default::default()
        },
        2,
    );
    let frame = emu.render();
    assert_eq!(
        (frame.cx, frame.cy),
        (0, 6),
        "a hidden cursor renders off-grid"
    );
    emu.feed(b"\x1b[?25h");
    let frame = emu.render();
    assert_eq!((frame.cx, frame.cy), (4, 2));
    assert_eq!(frame.cursor_shape, 1);
    assert!(!frame.cursor_blink);

    // A blinking bar.
    let frame = seeded(
        ScreenModes {
            cursor_shape: Some(CursorShape::Bar),
            cursor_blinking: true,
            ..Default::default()
        },
        2,
    )
    .render();
    assert_eq!((frame.cursor_shape, frame.cursor_blink), (2, true));

    // A linefeed at the region's bottom scrolls rows 1-3 only, under origin mode.
    let mut emu = seeded(
        ScreenModes {
            scroll_region: Some((1, 3)),
            origin: true,
            ..Default::default()
        },
        3,
    );
    let frame = emu.render();
    assert_eq!((frame.cx, frame.cy), (4, 3));
    emu.feed(b"\n");
    let lines = emu.render().lines;
    let text: Vec<_> = lines
        .iter()
        .map(|l| l.trim_start_matches("\x1b[0m"))
        .collect();
    assert_eq!(text, ["row0", "row2", "row3", "", "row4", "row5"]);

    // Autowrap off overwrites the last column; insert mode shifts the row right.
    let mut emu = seeded(
        ScreenModes {
            autowrap: false,
            ..Default::default()
        },
        0,
    );
    emu.feed(b"\x1b[1;19Habcd");
    let lines = emu.render().lines;
    assert_eq!(
        lines[0].trim_start_matches("\x1b[0m"),
        "row0              ad"
    );
    assert_eq!(lines[1].trim_start_matches("\x1b[0m"), "row1");
    let mut emu = seeded(
        ScreenModes {
            insert: true,
            ..Default::default()
        },
        0,
    );
    emu.feed(b"\x1b[1;1HX");
    assert_eq!(emu.render().lines[0].trim_start_matches("\x1b[0m"), "Xrow0");
}

#[test]
fn snapshot_seed_keeps_primary_history_out_of_alternate_screen() {
    let mut emu = SessionEmu::new(20, 2);
    seed_emulator(
        &mut emu,
        &crate::tmux::Screen {
            bracketed_paste: true,
            mouse: Default::default(),
            lines: vec!["history".into(), "alt first".into(), "alt second".into()],
            cx: 2,
            cy: 0,
            title: String::new(),
            alt_screen: true,
            modes: Default::default(),
        },
        2,
    );
    let frame = emu.render();
    assert!(frame.alt_screen);
    assert_eq!((frame.cx, frame.cy), (2, 0));
    assert!(frame.lines.join("\n").contains("alt first"));
    assert!(frame.lines.join("\n").contains("alt second"));
    assert!(!frame.lines.join("\n").contains("history"));
    emu.feed(b"\x1b[?1049l");
    let primary = emu.render();
    assert!(!primary.alt_screen);
    assert!(primary.lines.join("\n").contains("history"));
    assert!(!primary.lines.join("\n").contains("alt first"));
}

#[tokio::test]
async fn surviving_pane_restores_mouse_reporting_without_new_application_output() {
    use crate::emu::{MouseAction, MouseInput};

    let socket = crate::test_support::TmuxSocket::new();
    let tmux = crate::tmux::Tmux::new(&socket.path);
    for (index, modes) in [
        "",
        "\\033[?1000h",
        "\\033[?1002h\\033[?1006h",
        "\\033[?1003h\\033[?1006h",
        "\\033[?1002h\\033[?1005h",
        "\\033[?1006h", // Encoding alone must not turn on tracking.
        "\\033[?1002h\\033[?1006h\\033[?1002l\\033[?1006l",
    ]
    .into_iter()
    .enumerate()
    {
        let name = format!("mouse-recovery-{index}");
        tmux.spawn(
            &name,
            "/tmp",
            120,
            24,
            &[
                "bash".into(),
                "-c".into(),
                format!("printf '\\033[?1049h{modes}mouse-ready'; read -r unused"),
            ],
            true,
        )
        .await
        .unwrap();
        let cap = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let cap = tmux.capture(&name, 0).await.unwrap();
                if cap.lines.iter().any(|line| line.contains("mouse-ready")) {
                    break cap;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();

        // A fresh mirror sees only the retained snapshot: the app is blocked on input.
        let mut recovered = SessionEmu::new(120, 24);
        seed_emulator(&mut recovered, &cap, 24);
        let mut original = SessionEmu::new(120, 24);
        original.feed(modes.replace("\\033", "\x1b").as_bytes());
        let original_frame = original.render();
        let recovered_frame = recovered.render();
        assert!(recovered_frame.alt_screen);
        assert_eq!(
            recovered_frame.app_mouse, original_frame.app_mouse,
            "{index}"
        );
        assert_eq!(recovered_frame.app_drag, original_frame.app_drag, "{index}");
        for (action_index, action) in [
            MouseAction::Press,
            MouseAction::Release,
            MouseAction::Drag,
            MouseAction::WheelUp,
            MouseAction::WheelDown,
        ]
        .into_iter()
        .enumerate()
        {
            let event = MouseInput {
                action,
                button: 0,
                col: 100, // Exercise UTF-8 coordinates as well as legacy and SGR reports.
                row: 2,
            };
            assert_eq!(
                recovered.mouse_report(&event),
                original.mouse_report(&event),
                "mode case {index}, action {action_index}"
            );
        }
    }
}

#[tokio::test]
async fn exit_and_eof_flush_output_received_before_the_last_draw() {
    for exit in [false, true] {
        let manager = crate::session::test_manager(Config::default());
        let emu = Arc::new(Mutex::new(SessionEmu::new(80, 24)));
        let mut row = Live::new(SessionCfg::named("agent"));
        row.role = SessionRole::Agent(AgentLifetime::Temporary);
        row.capture.emu = Some(emu.clone());
        manager.live.write().await.insert("agent".into(), row);
        let _watch = manager.watching("agent");
        let (tx, rx) = mpsc::channel(2);
        let mut pending = vec![record(b"%output %1 \\033[H\\033[Jfinal output")];
        if exit {
            pending.push(PaneEvent::Exit);
        }
        drop(tx);
        manager
            .run_control_loop("agent", emu, PaneOutput::from_chunks(rx), pending)
            .await;
        assert!(
            manager
                .screen("agent")
                .await
                .unwrap()
                .lines
                .iter()
                .any(|line| line.contains("final output"))
        );
    }
}

#[tokio::test]
async fn osc52_is_published_once_for_watched_current_readers_including_on_exit() {
    let manager = crate::session::test_manager(Config::default());
    let emu = Arc::new(Mutex::new(SessionEmu::new(80, 24)));
    let mut row = Live::new(SessionCfg::named("agent"));
    row.run_id = 7;
    row.capture.emu = Some(emu.clone());
    manager.live.write().await.insert("agent".into(), row);
    let mut events = manager.application.subscribe();
    emu.lock().unwrap().feed(b"\x1b]52;c;aGVsbG8=\x07");
    manager.publish_clipboard("agent", &emu).await;
    assert!(events.try_recv().is_err(), "unwatched output stays pending");
    let _watch = manager.watching("agent");
    manager
        .handle_control_tick("agent", &emu, TickAction::ClipboardOnly)
        .await;
    assert!(
        matches!(events.try_recv().unwrap().event(), Event::Clipboard { name, run_id: 7, text } if name == "agent" && text == "hello")
    );
    manager.publish_clipboard("agent", &emu).await;
    assert!(events.try_recv().is_err(), "writes are consumed once");
    emu.lock().unwrap().feed(b"\x1b]52;c;ZmluYWw=\x07");
    manager
        .flush_control_exit("agent", &emu, &DrawSchedule::default())
        .await;
    assert!(
        matches!(events.try_recv().unwrap().event(), Event::Clipboard { text, .. } if text == "final")
    );
    manager
        .flush_control_exit("agent", &emu, &DrawSchedule::default())
        .await;
    assert!(
        events.try_recv().is_err(),
        "repeated exit cleanup cannot replay a copy"
    );

    emu.lock().unwrap().feed(b"\x1b]52;c;c3RhbGU=\x07");
    manager
        .live
        .write()
        .await
        .get_mut("agent")
        .unwrap()
        .capture
        .emu = Some(Arc::new(Mutex::new(SessionEmu::new(80, 24))));
    manager.publish_clipboard("agent", &emu).await;
    manager
        .flush_control_exit("agent", &emu, &DrawSchedule::default())
        .await;
    assert!(
        events.try_recv().is_err(),
        "replaced readers cannot change the clipboard"
    );
}

#[tokio::test]
async fn reattached_mirror_neither_loses_nor_repeats_output_around_its_snapshot() {
    let socket = crate::test_support::TmuxSocket::new();
    let manager = crate::session::test_manager_with_socket(Config::default(), socket.path.clone());
    // A quote and tmux syntax in the name exercise the in-band command's quoting.
    let name = "fence'#$x;y";
    let rows = 60;
    manager
        .tmux
        .spawn(
            name,
            "/tmp",
            20,
            rows,
            &[
                "bash".into(),
                "-c".into(),
                "i=0; while :; do echo $i; i=$((i+1)); sleep 0.002; done".into(),
            ],
            true,
        )
        .await
        .unwrap();
    // Enough numbers to check the seam against, however slowly the shell counts.
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let lines = manager.tmux.capture(name, 0).await.unwrap().lines;
            if lines.iter().any(|line| line.contains("20")) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the counter never reached 20");

    // Output keeps arriving while the snapshot is taken; the seam must be continuous.
    let Subscription {
        mut client,
        mut output,
        snapshot,
        replay,
    } = manager.attach_control(name, 20, rows).await.unwrap();
    let mut emu = SessionEmu::new(20, rows);
    seed_emulator(&mut emu, &snapshot.expect("tmux answers the capture"), rows);
    let mut replayed = 0;
    for event in replay {
        if let PaneEvent::Output(bytes) = event {
            replayed += 1;
            emu.feed(&bytes);
        }
    }
    while replayed < 3 {
        let event = tokio::time::timeout(Duration::from_secs(20), output.recv())
            .await
            .unwrap()
            .unwrap();
        if let PaneEvent::Output(bytes) = event {
            replayed += 1;
            emu.feed(&bytes);
        }
    }
    client.stop().await.unwrap();

    let screen = emu.render().lines;
    let mut numbers: Vec<u64> = screen
        .iter()
        // Rows carry SGR runs; the counter text has no `m`.
        .filter_map(|line| line.rsplit('m').next().map(str::trim))
        .filter(|line| !line.is_empty())
        .map(|line| line.parse().unwrap_or_else(|_| panic!("{screen:?}")))
        .collect();
    // The newest line may still be partial.
    numbers.pop();
    assert!(numbers.len() > 10, "{numbers:?}");
    for pair in numbers.windows(2) {
        assert_eq!(pair[1], pair[0] + 1, "{numbers:?}");
    }
}

#[test]
fn a_mirror_poisoned_elsewhere_stops_the_reader_so_end_handling_replaces_it() {
    let emu = Arc::new(Mutex::new(SessionEmu::new(80, 24)));
    let holder = emu.clone();
    std::thread::spawn(move || {
        let _held = holder.lock().unwrap();
        std::panic::resume_unwind(Box::new("fault while holding the mirror"));
    })
    .join()
    .unwrap_err();
    assert!(emu.is_poisoned());
    let event = record(b"%output %1 hello");
    assert!(matches!(feed_event(&emu, &event), Fed::Poisoned));
    let mut schedule = DrawSchedule::default();
    assert!(!process_event(&emu, &event, &mut schedule, true));
}
