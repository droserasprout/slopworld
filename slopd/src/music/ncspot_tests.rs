use super::*;

#[test]
fn relative_commands_reach_volume_endpoints_from_any_start() {
    for initial in [0, 35, 32768, u16::MAX] {
        for (target, percent) in [(0.0, 0u16), (0.42, 42), (1.0, 100)] {
            let mut actual = initial;
            for line in volume_commands(target).lines() {
                let (command, amount) = line.split_once(' ').unwrap();
                let delta = (u16::MAX / 100)
                    .checked_mul(amount.parse().unwrap())
                    .unwrap();
                actual = match command {
                    "voldown" => actual.saturating_sub(delta),
                    "volup" => actual.saturating_add(delta),
                    _ => panic!("unexpected volume command"),
                };
            }
            let expected = if target.to_bits() == 1.0_f32.to_bits() {
                u16::MAX
            } else {
                (u16::MAX / 100) * percent
            };
            assert_eq!(actual, expected, "initial={initial}, target={target}");
        }
    }
}

#[tokio::test]
async fn ipc_reads_initial_status_and_sets_absolute_volume() {
    let dir = crate::test_support::fixture("ncspot-test");
    let path = dir.join("ipc.sock");
    let listener = tokio::net::UnixListener::bind(&path).unwrap();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut stream = BufReader::new(stream);
        let mut command = String::new();
        stream.read_line(&mut command).await.unwrap();
        stream.read_line(&mut command).await.unwrap();
        stream.read_line(&mut command).await.unwrap();
        assert_eq!(command, "voldown 100\nvoldown 1\nvolup 42\n");
        stream.get_mut().write_all(b"{\"mode\":{\"Playing\":{}},\"playable\":{\"title\":\"Song\",\"artists\":[\"A\",\"B\"]}}\n").await.unwrap();
    });
    assert_eq!(
        snapshot(&path, Some(0.42)).await.unwrap(),
        (true, Some("A, B - Song".into()))
    );
    server.await.unwrap();
}
#[tokio::test]
async fn ipc_rejects_oversized_and_silent_responses() {
    for silent in [false, true] {
        let dir = crate::test_support::fixture("ncspot-test");
        let path = dir.join("ipc.sock");
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            if !silent {
                drop(stream.write_all(&vec![b'x'; 64 * 1024]).await);
            }
            std::future::pending::<()>().await;
        });
        let result = snapshot(&path, None).await.unwrap_err();
        if silent {
            assert!(result.to_string().contains("timed out"));
        } else {
            assert!(result.to_string().contains("truncated"));
        }
        server.abort();
        drop(server.await);
        tokio::fs::remove_dir_all(dir).await.unwrap();
    }
}

#[test]
fn status_handles_paused_stopped_and_missing_track() {
    assert_eq!(
        parse_status(r#"{"mode":"Stopped","playable":null}"#).unwrap(),
        (false, None)
    );
    assert_eq!(
        parse_status(r#"{"mode":{"Paused":0},"playable":{"title":"Episode"}}"#).unwrap(),
        (false, Some("Episode".into()))
    );
    parse_status("not json").unwrap_err();
}
#[tokio::test]
async fn missing_socket_is_a_bounded_error() {
    tokio::time::timeout(
        std::time::Duration::from_secs(20),
        snapshot(Path::new("/nonexistent/slopworld-ncspot.sock"), None),
    )
    .await
    .expect("missing socket lookup exceeded its deadline")
    .unwrap_err();
}

#[tokio::test]
async fn failed_volume_marker_is_retried_without_repeating_applied_ipc_commands() {
    let socket_owner = crate::test_support::TmuxSocket::new();
    let socket = socket_owner.path.clone();
    let tmux = crate::tmux::Tmux::new(&socket);
    let root = crate::test_support::fixture("music-volume");
    let ipc = root.join("ncspot.sock");
    let listener = tokio::net::UnixListener::bind(&ipc).unwrap();
    tmux.spawn(
        "player",
        root.to_str().unwrap(),
        80,
        24,
        &["sleep".into(), "60".into()],
        true,
    )
    .await
    .unwrap();
    tmux.mark_ncspot("player").await.unwrap();
    let server_tmux = tmux.clone();
    let server = tokio::spawn(async move {
        for attempt in 0..2 {
            let (mut stream, _) = listener.accept().await.unwrap();
            if attempt == 0 {
                server_tmux.kill("player").await.unwrap();
            }
            stream
                .write_all(b"{\"mode\":\"Stopped\",\"playable\":null}\n")
                .await
                .unwrap();
            let mut commands = Vec::new();
            stream.read_to_end(&mut commands).await.unwrap();
            assert_eq!(
                commands,
                if attempt == 0 {
                    volume_commands(0.42).into_bytes()
                } else {
                    Vec::new()
                }
            );
        }
    });
    let mut player = Player {
        session: Some("player".into()),
        socket: Some(ipc),
        volume: 0.42,
        ..Default::default()
    };
    player.state(&tmux, true).await.unwrap();
    assert_eq!(player.applied_volume, Some(0.42));
    assert_eq!(player.persisted_volume, None);
    tmux.spawn(
        "player",
        root.to_str().unwrap(),
        80,
        24,
        &["sleep".into(), "60".into()],
        true,
    )
    .await
    .unwrap();
    tmux.mark_ncspot("player").await.unwrap();
    player.state(&tmux, true).await.unwrap();
    assert_eq!(player.persisted_volume, Some(0.42));
    assert_eq!(tmux.ncspot_volume("player").await, Some(0.42));
    server.await.unwrap();
}

#[tokio::test]
async fn recovery_reports_surviving_player_without_changing_its_volume() {
    check_recovery(Some(0.42)).await;
}

#[tokio::test]
async fn recovery_applies_volume_when_no_applied_marker_exists() {
    check_recovery(None).await;
}

async fn check_recovery(saved_volume: Option<f32>) {
    let id = uuid::Uuid::new_v4();
    let socket_owner = crate::test_support::TmuxSocket::new();
    let tmux_socket = socket_owner.path.clone();
    let root = std::env::temp_dir().join(format!("ncspot-recovery-{id}"));
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }
    let _cleanup = Cleanup(root.clone());
    let output = tokio::process::Command::new("tmux")
        .args([
            "-S",
            &tmux_socket,
            "-f",
            "/dev/null",
            "new-session",
            "-d",
            "-s",
            "player",
            "--",
            "sleep",
            "60",
        ])
        .output()
        .await
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let old_tmux = crate::tmux::Tmux::new(&tmux_socket);
    if let Some(volume) = saved_volume {
        old_tmux.set_ncspot_volume("player", volume).await.unwrap();
    }

    let socket_dir = root.join("slopworld-ncspot/ncspot");
    tokio::fs::create_dir_all(&socket_dir).await.unwrap();
    let listener = tokio::net::UnixListener::bind(socket_dir.join("ncspot.sock")).unwrap();
    let server =
        tokio::spawn(async move {
            // A connecting reader can inspect a player before its pending gain is
            // applied. Only the periodic poll sends commands or writes the marker.
            for synchronize in [false, true] {
                let (mut stream, _) = listener.accept().await.unwrap();
                stream
            .write_all(b"{\"mode\":{\"Playing\":{}},\"playable\":{\"title\":\"Surviving song\"}}\n")
            .await
            .unwrap();
                let mut commands = Vec::new();
                stream.read_to_end(&mut commands).await.unwrap();
                let expected = if !synchronize || saved_volume.is_some() {
                    String::new()
                } else {
                    volume_commands(1.0)
                };
                assert_eq!(
                    commands,
                    expected.as_bytes(),
                    "recovery preserves applied volume but initializes an unapplied volume"
                );
            }
        });

    let tmux = crate::tmux::Tmux::new(tmux_socket);
    let sessions = super::super::tests::TestSessions::new(vec!["player".into()], tmux.clone());
    let music = Music::new(tmux.clone());
    music.recover_ncspot(&sessions, &root).await;
    assert!(
        music.state().await.session.is_none(),
        "an ordinary host terminal is not a player"
    );
    old_tmux.mark_ncspot("player").await.unwrap();
    music.recover_ncspot(&sessions, &root).await;
    let observed = music.state().await;
    assert_eq!(
        observed.volume.to_bits(),
        saved_volume.unwrap_or(1.0).to_bits()
    );
    let state = music.poll().await;
    assert!(state.playing);
    assert_eq!(state.source.as_deref(), Some("ncspot"));
    assert_eq!(state.session.as_deref(), Some("player"));
    assert_eq!(state.title.as_deref(), Some("Surviving song"));
    assert_eq!(
        state.volume.to_bits(),
        saved_volume.unwrap_or(1.0).to_bits()
    );
    server.await.unwrap();
    music.stop_ncspot(&sessions).await.unwrap();
    music.stop_ncspot(&sessions).await.unwrap();
    assert!(!tmux.exists("player").await);
    assert!(music.state().await.session.is_none());
}

/// A player whose session is gone must not query tmux on every later poll (SW-638).
/// Respawning a marked session under the same name proves the latch answers alone.
#[tokio::test]
async fn exited_player_is_reported_without_asking_tmux_again() {
    let socket_owner = crate::test_support::TmuxSocket::new();
    let tmux = crate::tmux::Tmux::new(&socket_owner.path);
    let root = crate::test_support::fixture("music-exited");
    let spawn_marked = || async {
        tmux.spawn(
            "player",
            root.to_str().unwrap(),
            80,
            24,
            &["sleep".into(), "60".into()],
            true,
        )
        .await
        .unwrap();
        tmux.mark_ncspot("player").await.unwrap();
    };
    spawn_marked().await;
    let mut player = Player {
        session: Some("player".into()),
        ..Default::default()
    };
    let live = player.state(&tmux, true).await.unwrap();
    assert!(live.active && live.error.is_none());

    tmux.kill("player").await.unwrap();
    let exited = player.state(&tmux, true).await.unwrap();
    assert!(exited.error.as_deref().unwrap().contains("exited"));
    assert_eq!(exited.session.as_deref(), Some("player"));

    spawn_marked().await;
    assert_eq!(player.state(&tmux, true).await.unwrap(), exited);
    assert_eq!(player.state(&tmux, false).await.unwrap(), exited);
}
