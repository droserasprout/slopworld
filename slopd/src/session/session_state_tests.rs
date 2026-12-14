use super::*;
use crate::clock::unix_ms;
use crate::session::{AgentLifetime, SessionRole};

#[tokio::test]
async fn activity_decay_ignores_changes_to_the_epoch_timestamp() {
    let (manager, mut emu) = quiet_session().await;
    emu.feed(b"fresh activity");
    manager.apply_frame("agent", emu.render()).await;
    // An old wall-clock timestamp must not expire a fresh monotonic interval.
    manager
        .live
        .write()
        .await
        .get_mut("agent")
        .unwrap()
        .last_change = 0;
    manager.retick().await;
    assert_eq!(manager.live.read().await["agent"].state, State::Working);
}

#[tokio::test]
async fn future_epoch_timestamp_cannot_delay_monotonic_idle_deadline() {
    let (manager, _) = quiet_session().await;
    {
        let mut live = manager.live.write().await;
        let row = live.get_mut("agent").unwrap();
        row.last_change = u64::MAX;
        row.activity_at = Some(Instant::now() - Duration::from_millis(IDLE_MS));
        row.retick_seq = row.seq;
    }
    assert_eq!(manager.maintenance_delay().await, Duration::ZERO);
    for catalog in [
        crate::application::catalogs::Catalog::Config,
        crate::application::catalogs::Catalog::Presets,
        crate::application::catalogs::Catalog::Jukebox,
    ] {
        manager.application.catalogs.claim(catalog, unix_ms());
    }
    assert_eq!(
        manager.application.maintenance_delay(&manager).await,
        Duration::ZERO
    );
    manager.retick().await;
    let live = manager.live.read().await;
    assert_eq!(live["agent"].state, State::Idle);
    assert_eq!(live["agent"].last_change, u64::MAX);
}

// Seed a captured, overdue session without activity persistence or unrelated polling.
async fn quiet_session() -> (Arc<SessionRuntime>, crate::emu::SessionEmu) {
    let manager = crate::session::test_manager(Config::default());
    let mut live = Live::new(SessionCfg::named("agent"));
    live.role = SessionRole::Agent(AgentLifetime::Temporary);
    manager.live.write().await.insert("agent".into(), live);
    let mut emu = crate::emu::SessionEmu::new(80, 24);
    emu.feed(b"old output");
    manager.apply_frame("agent", emu.render()).await;
    {
        let mut live = manager.live.write().await;
        let live = live.get_mut("agent").unwrap();
        live.last_change = 0;
        live.activity_at = None;
        live.state_since = 0;
    }
    // Prevent unrelated polling from suspending retick before it reaches classification.
    manager
        .application
        .catalogs
        .config_checked
        .store(u64::MAX, Ordering::Relaxed);
    manager
        .application
        .catalogs
        .presets_checked
        .store(u64::MAX, Ordering::Relaxed);
    manager
        .application
        .catalogs
        .jukebox_checked
        .store(u64::MAX, Ordering::Relaxed);
    manager
        .host_metadata
        .checked
        .store(u64::MAX, Ordering::Relaxed);
    (manager, emu)
}

#[tokio::test]
async fn retick_does_not_overwrite_fresh_terminal_activity() {
    let (manager, mut emu) = quiet_session().await;
    let snapshots = manager.retick_snapshots(Instant::now()).await;
    let previous = &snapshots[0];

    // Retick holds the old frame snapshot. Commit new output before its classification resumes.
    emu.feed(b"\r\nnew output");
    manager.apply_frame("agent", emu.render()).await;
    assert!(matches!(
        manager.commit_retick(previous, State::Idle).await,
        (false, None, None)
    ));

    {
        let live = manager.live.read().await;
        let live = &live["agent"];
        assert_eq!(live.state, State::Working);
        assert_ne!(
            live.retick_seq, live.seq,
            "new output was never classified by retick"
        );
    }
    manager.retick().await;
    let live = manager.live.read().await;
    assert_eq!(live["agent"].state, State::Working);
    assert_eq!(live["agent"].retick_seq, live["agent"].seq);
}

#[tokio::test]
async fn retick_does_not_revive_a_stopped_session() {
    let (manager, _) = quiet_session().await;
    let snapshots = manager.retick_snapshots(Instant::now()).await;
    let previous = &snapshots[0];
    manager
        .live
        .write()
        .await
        .get_mut("agent")
        .unwrap()
        .set_state(State::Down);
    assert!(matches!(
        manager.commit_retick(previous, State::Idle).await,
        (false, None, None)
    ));

    let live = manager.live.read().await;
    assert_eq!(live["agent"].state, State::Down);
    assert_eq!(live["agent"].retick_seq, 0);
}

#[tokio::test]
async fn retick_does_not_classify_a_replacement_run_with_the_same_sequence() {
    let (manager, _) = quiet_session().await;
    let snapshots = manager.retick_snapshots(Instant::now()).await;
    let previous = &snapshots[0];
    {
        let mut live = manager.live.write().await;
        let live = live.get_mut("agent").unwrap();
        live.run_id += 1;
        live.last_change = unix_ms();
        live.activity_at = Some(Instant::now());
    }
    assert!(matches!(
        manager.commit_retick(previous, State::Idle).await,
        (false, None, None)
    ));

    let live = manager.live.read().await;
    assert_eq!(live["agent"].state, State::Working);
    assert_eq!(live["agent"].retick_seq, 0);
}

#[test]
fn activity_decay_has_an_exact_deadline() {
    let last_change = Instant::now();
    let idle = Duration::from_millis(IDLE_MS);
    let deadline = last_change + idle;
    assert_eq!(
        classify_activity(
            false,
            Some(last_change),
            idle,
            deadline - Duration::from_millis(1)
        ),
        State::Working
    );
    assert_eq!(
        classify_activity(false, Some(last_change), idle, deadline),
        State::Idle
    );
    assert_eq!(
        classify_activity(true, Some(last_change), idle, deadline),
        State::Working
    );
    assert_eq!(classify_activity(false, None, idle, deadline), State::Idle);
}

#[tokio::test]
async fn classification_deadlines_cover_decay_and_inactive_sessions() {
    let (manager, _) = quiet_session().await;
    manager.retick().await;
    let mut sessions = manager.live.write().await;
    let live = sessions.get_mut("agent").unwrap();
    let now = Instant::now();
    assert_eq!(classification_deadline(live, now), None);
    {
        live.set_state(State::Working);
        live.activity_at = Some(now);
        assert_eq!(
            classification_deadline(live, now),
            Some(now + Duration::from_millis(IDLE_MS))
        );
    }
    live.seq += 1;
    assert_eq!(classification_deadline(live, now), Some(now));
    live.set_state(State::Down);
    assert_eq!(classification_deadline(live, now), None);
    live.set_state(State::Working);
    live.screen = None;
    assert_eq!(classification_deadline(live, now), None);
}

#[tokio::test]
async fn working_state_decays_without_new_output() {
    let (manager, _) = quiet_session().await;
    manager
        .live
        .write()
        .await
        .get_mut("agent")
        .unwrap()
        .set_state(State::Working);
    manager.retick().await;
    assert_eq!(manager.live.read().await["agent"].state, State::Idle);
}

#[tokio::test]
async fn delayed_activity_cannot_overwrite_newer_state_or_restore_cleared_history() {
    let Some(_root) = crate::test_support::isolated() else {
        return;
    };
    let (manager, _) = quiet_session().await;
    let older = ActivityRecord::from_live(&manager.live.read().await["agent"]);
    let ordering = manager.activity_mutation.lock().await;
    let old_write = manager.persist_activity("agent", older);
    tokio::pin!(old_write);
    assert!(futures::poll!(old_write.as_mut()).is_pending());
    let newer = {
        let mut live = manager.live.write().await;
        let row = live.get_mut("agent").unwrap();
        row.set_state(State::Idle);
        row.state_since = 42;
        ActivityRecord::from_live(row)
    };
    let new_write = manager.persist_activity("agent", newer);
    tokio::pin!(new_write);
    assert!(futures::poll!(new_write.as_mut()).is_pending());
    drop(ordering);
    old_write.await;
    new_write.await;
    let saved = manager.activity_cache.get("agent").unwrap();
    assert_eq!(saved.state, State::Idle);
    assert_eq!(saved.state_since, 42);

    let older = ActivityRecord::from_live(&manager.live.read().await["agent"]);
    let ordering = manager.activity_mutation.lock().await;
    let old_write = manager.persist_activity("agent", older);
    tokio::pin!(old_write);
    assert!(futures::poll!(old_write.as_mut()).is_pending());
    super::super::lifecycle::stop::reset_process_state(
        manager.live.write().await.get_mut("agent").unwrap(),
    );
    drop(ordering);
    tokio::join!(manager.clear_activity("agent"), old_write);
    assert!(manager.activity_cache.get("agent").is_none());
}

#[tokio::test]
async fn retick_does_not_classify_a_replacement_identity_with_matching_counters() {
    let (manager, _) = quiet_session().await;
    let previous = manager.retick_snapshots(Instant::now()).await.remove(0);
    manager
        .live
        .write()
        .await
        .get_mut("agent")
        .unwrap()
        .cfg
        .state_id = crate::storage_id::draft_identity();
    assert!(matches!(
        manager.commit_retick(&previous, State::Idle).await,
        (false, None, None)
    ));
    assert_eq!(manager.live.read().await["agent"].state, State::Working);
}

/// Decay ends the turn; the notification waits for the turn to be long enough.
#[tokio::test]
async fn decay_notifies_a_finished_turn_only_after_the_minimum_work_time() {
    let (manager, _) = quiet_session().await;
    let mut events = manager.application.subscribe();
    let decay = |since: u64, last: u64| {
        let manager = manager.clone();
        async move {
            {
                let mut live = manager.live.write().await;
                let row = live.get_mut("agent").unwrap();
                row.state = State::Working;
                row.state_since = since;
                row.last_change = last;
                row.activity_at = Some(Instant::now() - Duration::from_millis(IDLE_MS));
                row.retick_seq = row.seq;
            }
            manager.retick().await;
            assert_eq!(manager.live.read().await["agent"].state, State::Idle);
        }
    };
    let turn_ends = |events: &mut tokio::sync::broadcast::Receiver<_>| {
        std::iter::from_fn(|| events.try_recv().ok())
            .filter(|message: &Arc<crate::application::EventMessage>| {
                matches!(message.event(), Event::Notification { notification } if notification.session == "agent")
            })
            .count()
    };

    // The default minimum is thirty seconds.
    decay(1_000, 20_000).await;
    assert_eq!(turn_ends(&mut events), 0);
    decay(1_000, 41_000).await;
    assert_eq!(turn_ends(&mut events), 1);
}

/// SW-227: Claude can stop repainting its working line mid-turn. A frozen screen that
/// still shows it stays Working past the ordinary idle window, and raises no turn_ended,
/// until the bounded working-line window ends.
#[tokio::test]
async fn frozen_working_line_outlasts_the_idle_window_but_not_its_bound() {
    let (manager, mut emu) = quiet_session().await;
    emu.feed(
        "\x1b[2J\x1b[H\u{273b} Compiling\u{2026} (41s \u{b7} esc to interrupt)\r\n\r\n\
         \u{2500}\u{2500}\u{2500}\u{2500}\r\n\u{276f} \r\n\u{2500}\u{2500}\u{2500}\u{2500}\r\n  \
         ? for shortcuts"
            .as_bytes(),
    );
    manager.apply_frame("agent", emu.render()).await;
    let overdue = |ms: u64| {
        let manager = manager.clone();
        async move {
            let mut live = manager.live.write().await;
            let row = live.get_mut("agent").unwrap();
            row.set_state(State::Working);
            row.activity_at = Some(Instant::now() - Duration::from_millis(ms));
            row.retick_seq = row.seq;
        }
    };
    overdue(IDLE_MS).await;
    {
        let live = manager.live.read().await;
        assert_eq!(
            idle_window(&live["agent"]),
            Duration::from_millis(WORKING_LINE_IDLE_MS)
        );
    }
    assert!(manager.maintenance_delay().await > Duration::ZERO);
    manager.retick().await;
    assert_eq!(manager.live.read().await["agent"].state, State::Working);
    overdue(WORKING_LINE_IDLE_MS).await;
    assert_eq!(manager.maintenance_delay().await, Duration::ZERO);
    manager.retick().await;
    assert_eq!(manager.live.read().await["agent"].state, State::Idle);
    // The line gone (turn over), an unchanged screen decays at the ordinary window.
    emu.feed(b"\x1b[2J\x1b[H\xe2\x97\x8f Done.\r\n\xe2\x9d\xaf ");
    manager.apply_frame("agent", emu.render()).await;
    let live = manager.live.read().await;
    assert_eq!(idle_window(&live["agent"]), Duration::from_millis(IDLE_MS));
}
