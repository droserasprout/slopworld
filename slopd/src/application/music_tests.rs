use crate::application::test_support::Fixture;

/// These publication tests never need host-terminal lifecycle operations.
struct NoHosts;
impl crate::music::HostSessions for NoHosts {
    async fn host_sessions(&self) -> Vec<String> {
        panic!("unexpected host listing")
    }
    async fn launch(
        &self,
        _: &str,
        _: String,
        _: Option<u16>,
        _: Option<u16>,
    ) -> anyhow::Result<String> {
        panic!("unexpected host launch")
    }
    async fn stop(&self, _: &str) -> anyhow::Result<()> {
        panic!("unexpected host stop")
    }
}

#[tokio::test]
async fn music_poll_publishes_only_changed_snapshots() {
    let fixture = Fixture::new();
    let services = &fixture.services;
    let mut events = services.subscribe();
    let mut last = None;
    services.publish_music_if_changed(&mut last).await;
    assert!(matches!(
        events.try_recv().unwrap().event(),
        crate::application::Event::Audio { .. }
    ));
    services.publish_music_if_changed(&mut last).await;
    assert!(matches!(
        events.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
    let request = crate::shared::wire::AudioRequest {
        volume: Some(0.5),
        ..Default::default()
    }
    .into();
    services.music.select(&NoHosts, request).await;
    services.publish_music_if_changed(&mut last).await;
    let event = events.try_recv().unwrap();
    assert!(
        matches!(event.event(), crate::application::Event::Audio { audio } if audio.volume.to_bits() == 0.5_f32.to_bits())
    );
    services.publish_music_if_changed(&mut last).await;
    assert!(matches!(
        events.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
}

#[tokio::test]
async fn music_poll_task_publishes_initial_state_and_accepts_shutdown() {
    let fixture = Fixture::new();
    let services = &fixture.services;
    let mut events = services.subscribe();
    let poll = services.spawn_music_poll();
    let initial = tokio::time::timeout(std::time::Duration::from_secs(20), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        initial.event(),
        crate::application::Event::Audio { .. }
    ));
    poll.abort();
    assert!(poll.await.unwrap_err().is_cancelled());
}

/// The next Audio event's volume within `limit`, skipping unrelated events.
async fn next_audio_volume(
    events: &mut tokio::sync::broadcast::Receiver<std::sync::Arc<crate::application::EventMessage>>,
    limit: std::time::Duration,
) -> Option<f32> {
    tokio::time::timeout(limit, async {
        loop {
            if let crate::application::Event::Audio { audio } = events.recv().await.unwrap().event()
            {
                return audio.volume;
            }
        }
    })
    .await
    .ok()
}

async fn set_volume(services: &crate::application::Services, volume: f32) {
    let request = crate::shared::wire::AudioRequest {
        volume: Some(volume),
        ..Default::default()
    }
    .into();
    services.music.select(&NoHosts, request).await;
}

/// With no root client connected the poll stays parked (no tmux or ncspot queries), and
/// the first viewer resumes it (SW-638).
#[tokio::test]
async fn music_poll_idles_until_a_root_viewer_connects() {
    let fixture = Fixture::new();
    let services = &fixture.services;
    let mut events = services.subscribe();
    let poll = services.spawn_music_poll();
    let second = std::time::Duration::from_secs(1);
    assert!(next_audio_volume(&mut events, 3 * second).await.is_some());

    set_volume(services, 0.5).await;
    // An ungated poll would have published this within its 500 ms period.
    assert!(
        next_audio_volume(&mut events, second + second / 5)
            .await
            .is_none()
    );

    let _viewer = services.root_viewer();
    let resumed = next_audio_volume(&mut events, 3 * second).await;
    assert_eq!(resumed.map(f32::to_bits), Some(0.5_f32.to_bits()));
    poll.abort();
}

/// A change made through SlopWorld wakes the poll before its idle period elapses.
#[tokio::test]
async fn music_poll_wakes_on_selection_while_idle() {
    let fixture = Fixture::new();
    let services = &fixture.services;
    let _viewer = services.root_viewer();
    let mut events = services.subscribe();
    let poll = services.spawn_music_poll();
    let second = std::time::Duration::from_secs(1);
    assert!(next_audio_volume(&mut events, 3 * second).await.is_some());

    set_volume(services, 0.3).await;
    // Nothing plays, so only the change notification explains a publish inside the 2 s period.
    let woken = next_audio_volume(&mut events, second).await;
    assert_eq!(woken.map(f32::to_bits), Some(0.3_f32.to_bits()));
    poll.abort();
}

/// A volume chosen before ncspot's socket exists still reaches the player after the last
/// viewer left: the parked poll retries it with backoff instead of waiting for a viewer.
#[tokio::test]
async fn parked_music_poll_applies_a_volume_once_the_player_socket_appears() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    let fixture = Fixture::new();
    let services = &fixture.services;
    // The services' own tmux server; the fixture's directory holds its socket.
    std::fs::create_dir_all(&fixture.root).unwrap();
    let server = fixture.root.join("tmux");
    let tmux = crate::tmux::Tmux::new(server.to_str().unwrap());
    tmux.spawn(
        "player",
        "/tmp",
        80,
        24,
        &["sleep".into(), "60".into()],
        true,
    )
    .await
    .unwrap();
    tmux.mark_ncspot("player").await.unwrap();
    let ipc = fixture.root.join("ncspot.sock");
    services
        .music
        .adopt_ncspot_for_test("player", ipc.clone())
        .await;
    set_volume(services, 0.3).await;

    // No viewer ever connects: the startup poll finds no socket and parks.
    let poll = services.spawn_music_poll();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let listener = tokio::net::UnixListener::bind(&ipc).unwrap();
    let (stream, _) = tokio::time::timeout(std::time::Duration::from_secs(20), listener.accept())
        .await
        .expect("the parked poll never retried the pending volume")
        .unwrap();
    let mut stream = tokio::io::BufReader::new(stream);
    let mut commands = String::new();
    while !commands.contains("volup 30\n") {
        assert_ne!(
            stream.read_line(&mut commands).await.unwrap(),
            0,
            "{commands:?}"
        );
    }
    stream
        .get_mut()
        .write_all(b"{\"mode\":\"Stopped\",\"playable\":null}\n")
        .await
        .unwrap();
    drop(stream);
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while services.music.volume_pending().await {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the applied volume stays pending");
    poll.abort();
    drop(
        std::process::Command::new("tmux")
            .args(["-S", server.to_str().unwrap(), "kill-server"])
            .output(),
    );
}
