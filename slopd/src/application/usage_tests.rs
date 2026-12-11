use super::*;
use crate::application::test_support::Fixture;

#[tokio::test]
async fn usage_broadcasts_only_when_the_readout_changes() {
    let fixture = Fixture::new();
    let services = &fixture.services;
    let mut events = services.subscribe();
    let unchanged = crate::usage::Snapshot::default();
    services.set_usage(unchanged).await;
    assert!(events.try_recv().is_err());

    let changed = crate::usage::Snapshot {
        ok: true,
        sources: vec!["test".into()],
        ..Default::default()
    };
    services.set_usage(changed.clone()).await;
    let event = events.try_recv().expect("usage event");
    assert!(matches!(event.event(), Event::Usage { usage } if usage == &changed));
    assert_eq!(services.usage().await, changed);
    assert!(matches!(
        events.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
}

#[tokio::test]
async fn provider_fetch_times_publish_but_loop_timestamps_do_not() {
    let fixture = Fixture::new();
    let services = &fixture.services;
    let mut snapshot = crate::usage::Snapshot {
        ok: true,
        fetched_ms: 100,
        source_fetched_ms: [("test".to_owned(), 100)].into(),
        sources: vec!["test".into()],
        ..Default::default()
    };
    services.set_usage(snapshot.clone()).await;
    let mut events = services.subscribe();

    snapshot.fetched_ms = 200;
    services.set_usage(snapshot.clone()).await;
    assert_eq!(services.usage().await, snapshot);
    assert!(matches!(
        events.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));

    snapshot.source_fetched_ms.insert("test".into(), 300);
    services.set_usage(snapshot.clone()).await;
    let event = events.try_recv().expect("usage event");
    assert!(matches!(event.event(), Event::Usage { usage } if usage == &snapshot));
}

#[tokio::test]
async fn usage_loop_runs_without_sessions_and_releases_settings_on_shutdown() {
    let fixture = Fixture::new();
    let services = &fixture.services;
    services
        .set_usage(crate::usage::Snapshot {
            ok: true,
            sources: vec!["previous".into()],
            ..Default::default()
        })
        .await;
    let mut events = services.subscribe();
    let config = Arc::new(tokio::sync::RwLock::new(Arc::new(
        crate::config::Config::default(),
    )));
    let weak = Arc::downgrade(&config);
    let _viewer = services.usage_viewer();
    let poll = services.spawn_usage_poll(DaemonSettings::new(config));
    let event = tokio::time::timeout(std::time::Duration::from_secs(3), events.recv())
        .await
        .unwrap()
        .unwrap();
    let Event::Usage { usage } = event.event() else {
        panic!("expected usage event")
    };
    assert!(usage.sources.is_empty());
    assert!(usage.rows.iter().all(|row| !row.poll));
    assert_eq!(services.usage().await, *usage);
    assert!(weak.upgrade().is_some());
    poll.abort();
    assert!(poll.await.unwrap_err().is_cancelled());
    assert!(weak.upgrade().is_none());
}

fn previous_readout() -> crate::usage::Snapshot {
    crate::usage::Snapshot {
        ok: true,
        sources: vec!["previous".into()],
        ..Default::default()
    }
}

async fn assert_no_lap(
    events: &mut tokio::sync::broadcast::Receiver<Arc<crate::application::EventMessage>>,
) {
    // A lap republishes the default readout over `previous_readout`, so it would emit.
    let lap = tokio::time::timeout(std::time::Duration::from_millis(300), events.recv()).await;
    assert!(lap.is_err(), "usage polled with no root client connected");
}

async fn expect_lap(
    events: &mut tokio::sync::broadcast::Receiver<Arc<crate::application::EventMessage>>,
) {
    let event = tokio::time::timeout(std::time::Duration::from_secs(3), events.recv())
        .await
        .expect("a connect polls promptly")
        .unwrap();
    assert!(matches!(event.event(), Event::Usage { .. }));
}

#[tokio::test]
async fn usage_polls_only_while_a_root_client_is_connected() {
    let fixture = Fixture::new();
    let services = &fixture.services;
    services.set_usage(previous_readout()).await;
    let mut events = services.subscribe();
    let config = Arc::new(tokio::sync::RwLock::new(Arc::new(
        crate::config::Config::default(),
    )));
    let poll = services.spawn_usage_poll(DaemonSettings::new(config));
    assert_no_lap(&mut events).await;

    // The first connect does not wait out the 30 s idle look-ahead.
    let first = services.usage_viewer();
    let second = services.usage_viewer();
    expect_lap(&mut events).await;

    // One remaining client keeps the loop on its normal schedule (next lap after 30 s).
    drop(first);
    services.set_usage(previous_readout()).await;
    assert!(matches!(
        events.recv().await.unwrap().event(),
        Event::Usage { .. }
    ));
    assert_no_lap(&mut events).await;

    // The last disconnect idles the loop; a reconnect polls again promptly.
    drop(second);
    assert_no_lap(&mut events).await;
    let _again = services.usage_viewer();
    expect_lap(&mut events).await;
    poll.abort();
}
