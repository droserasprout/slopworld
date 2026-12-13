use super::*;
use std::os::unix::fs::PermissionsExt;

fn isolated_tmux() -> Option<std::path::PathBuf> {
    crate::test_support::isolated_with_env(|command, root| {
        command
            .env("PATH", root.join("bin"))
            .env("TMUX_TEST_LOG", root.join("commands"))
            .env("TMUX_TMPDIR", root.join("sockets"));
    })
}

fn mock_tmux(root: &std::path::Path, script: &str) {
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let path = bin.join("tmux");
    std::fs::write(&path, format!("#!/bin/sh\n{script}")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
}

#[tokio::test]
async fn terminal_colors_reach_running_and_later_servers() {
    let owner = crate::test_support::TmuxSocket::new();
    let tmux = Tmux::new(&owner.path);
    let style = async || {
        let shown = tmux.run(&["show-options", "-wgv", "window-style"]).await;
        shown.unwrap().trim().to_owned()
    };
    let dark = TerminalColors {
        foreground: [0xd3, 0xcb, 0xb8],
        background: [0x14, 0x12, 0x0e],
    };
    tmux.set_terminal_colors(dark).await;
    assert!(
        !tmux.server_running().await.unwrap(),
        "a report starts no server"
    );

    tmux.run(&[
        "-f",
        "/dev/null",
        "new-session",
        "-d",
        "-s",
        "fixture",
        "sleep",
        "60",
    ])
    .await
    .unwrap();
    tmux.ensure_server().await.unwrap();
    assert_eq!(style().await, "fg=#d3cbb8,bg=#14120e");

    tmux.set_terminal_colors(TerminalColors {
        foreground: [0x58, 0x6e, 0x75],
        background: [0xfd, 0xf6, 0xe3],
    })
    .await;
    assert_eq!(style().await, "fg=#586e75,bg=#fdf6e3");
}

#[tokio::test]
async fn systemd_startup_uses_distinct_units_for_sockets_and_restarts() {
    let Some(root) = isolated_tmux() else {
        return;
    };
    mock_tmux(
        &root,
        r#"
printf '%s\n' "$*" >> "$TMUX_TEST_LOG"
case "$6" in
list-sessions)
    if [ -f "$TMUX_TEST_LOG.ready.$3" ]; then
        printf 'no sessions' >&2
    else
        printf 'no server running on socket' >&2
    fi
    exit 1;;
start-server) : > "$TMUX_TEST_LOG.ready.$3";;
esac
"#,
    );
    let runner = root.join("bin/systemd-run");
    std::fs::write(
        &runner,
        r#"#!/bin/sh
printf '%s\n' "$@" >> "$TMUX_TEST_LOG.systemd"
while [ "$1" != '--' ]; do shift; done
shift
exec "$@"
"#,
    )
    .unwrap();
    std::fs::set_permissions(runner, std::fs::Permissions::from_mode(0o700)).unwrap();

    Tmux::new("first").ensure_server().await.unwrap();
    Tmux::new("second").ensure_server().await.unwrap();
    std::fs::remove_file(root.join("commands.ready.first")).unwrap();
    Tmux::new("first").ensure_server().await.unwrap();

    let commands = std::fs::read_to_string(root.join("commands.systemd")).unwrap();
    let units: std::collections::HashSet<_> = commands
        .lines()
        .filter(|line| line.starts_with("--unit=slopworld-tmux-"))
        .collect();
    assert_eq!(units.len(), 3, "each server attempt owns a distinct unit");
    for flag in [
        "--property=Type=forking",
        "--collect",
        "--setenv=TMUX_TMPDIR",
        // A killed test run cannot leave its server behind for longer than this.
        &format!("--property=RuntimeMaxSec={TEST_SERVER_MAX_SECS}"),
    ] {
        assert_eq!(commands.lines().filter(|line| *line == flag).count(), 3);
    }
    assert!(commands.contains(
        "tmux\n-u\n-L\nfirst\n-f\n/dev/null\nstart-server\n;\nset-option\n-s\nexit-empty\noff"
    ));
    assert!(commands.contains(
        "tmux\n-u\n-L\nsecond\n-f\n/dev/null\nstart-server\n;\nset-option\n-s\nexit-empty\noff"
    ));
}

#[tokio::test]
async fn systemd_startup_preserves_the_explicit_fixture_socket_path() {
    let Some(root) = isolated_tmux() else {
        return;
    };
    mock_tmux(
        &root,
        r#"
case "$6" in
list-sessions)
    if [ -f "$TMUX_TEST_LOG.ready" ]; then
        printf 'no sessions' >&2
    else
        printf 'no server running on socket' >&2
    fi
    exit 1;;
start-server) : > "$TMUX_TEST_LOG.ready";;
esac
"#,
    );
    let runner = root.join("bin/systemd-run");
    std::fs::write(
        &runner,
        r#"#!/bin/sh
printf '%s\n' "$@" >> "$TMUX_TEST_LOG.systemd"
while [ "$1" != '--' ]; do shift; done
shift
exec "$@"
"#,
    )
    .unwrap();
    std::fs::set_permissions(runner, std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = root.join("socket");
    Tmux::new(socket.to_str().unwrap())
        .ensure_server()
        .await
        .unwrap();
    let commands = std::fs::read_to_string(root.join("commands.systemd")).unwrap();
    assert!(commands.contains(&format!(
        "tmux\n-u\n-S\n{}\n-f\n/dev/null\nstart-server",
        socket.display()
    )));
}

#[tokio::test]
async fn server_check_errors_stop_spawn_before_session_creation() {
    let Some(root) = isolated_tmux() else {
        return;
    };
    mock_tmux(
        &root,
        "printf '%s\n' \"$*\" >> \"$TMUX_TEST_LOG\"\nprintf 'error connecting to socket (Permission denied)' >&2\nexit 1\n",
    );
    let tmux = Tmux::new("test");
    let error = tmux
        .spawn("name", "/tmp", 80, 24, &["true".into()], false)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("Permission denied"));
    let commands = std::fs::read_to_string(root.join("commands")).unwrap();
    assert!(!commands.contains("start-server"));
    assert!(!commands.contains("new-session"));
}

#[tokio::test]
async fn inline_startup_failure_stops_session_creation() {
    let Some(root) = isolated_tmux() else {
        return;
    };
    mock_tmux(
        &root,
        r#"
printf '%s\n' "$*" >> "$TMUX_TEST_LOG"
case "$6" in
list-sessions) printf 'no server running on socket' >&2; exit 1;;
start-server) exit 1;;
esac
"#,
    );
    let tmux = Tmux::new("test");
    tmux.spawn("name", "/tmp", 80, 24, &["true".into()], false)
        .await
        .unwrap_err();
    let commands = std::fs::read_to_string(root.join("commands")).unwrap();
    assert!(commands.contains("start-server"));
    assert!(!commands.contains("new-session"));
}

#[tokio::test]
async fn successful_inline_command_without_ready_server_stops_session_creation() {
    let Some(root) = isolated_tmux() else {
        return;
    };
    mock_tmux(
        &root,
        r#"
printf '%s\n' "$*" >> "$TMUX_TEST_LOG"
case "$6" in
list-sessions) printf 'no server running on socket' >&2; exit 1;;
esac
"#,
    );
    let error = Tmux::new("test")
        .spawn("name", "/tmp", 80, 24, &["true".into()], false)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("left no ready server"));
    let commands = std::fs::read_to_string(root.join("commands")).unwrap();
    assert!(commands.contains("start-server"));
    assert!(!commands.contains("new-session"));
}

#[tokio::test]
async fn failed_host_marker_rolls_back_the_created_session_id() {
    let Some(root) = isolated_tmux() else {
        return;
    };
    mock_tmux(
        &root,
        r#"
printf '%s\n' "$*" >> "$TMUX_TEST_LOG"
case "$6" in
new-session) printf '$42\n';;
set-option) case "$*" in *@slopworld_host*) exit 1;; esac;;
esac
"#,
    );
    let tmux = Tmux::new("test");
    tmux.spawn("reused-name", "/tmp", 80, 24, &["true".into()], true)
        .await
        .unwrap_err();
    let commands = std::fs::read_to_string(root.join("commands")).unwrap();
    assert!(commands.contains("kill-session -t $42"));
    assert!(!commands.contains("kill-session -t reused-name"));
}

#[tokio::test]
async fn unreadable_created_identity_rolls_back_the_exact_session_name() {
    let Some(root) = isolated_tmux() else {
        return;
    };
    mock_tmux(
        &root,
        r#"
printf '%s\n' "$*" >> "$TMUX_TEST_LOG"
case "$6" in
new-session) printf 'noise\n';;
esac
"#,
    );
    let error = Tmux::new("test")
        .spawn("fresh", "/tmp", 80, 24, &["true".into()], false)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("created session identity"));
    let commands = std::fs::read_to_string(root.join("commands")).unwrap();
    assert!(commands.contains("kill-session -t =fresh"), "{commands}");
}

#[tokio::test]
async fn clear_activity_attempts_both_removals_and_reports_failure() {
    let Some(root) = isolated_tmux() else {
        return;
    };
    mock_tmux(
        &root,
        "printf '%s\n' \"$*\" >> \"$TMUX_TEST_LOG\"\nexit 1\n",
    );
    assert!(Tmux::new("test").clear_activity("name").await.is_err());
    let commands = std::fs::read_to_string(root.join("commands")).unwrap();
    assert!(commands.contains("@slopworld_state"));
    assert!(commands.contains("@slopworld_state_since"));
}

#[tokio::test]
async fn missing_tmux_binary_reads_as_no_running_sessions() {
    let Some(root) = isolated_tmux() else {
        return;
    };
    std::fs::create_dir_all(root.join("bin")).unwrap();
    let tmux = Tmux::new("missing");
    assert!(!tmux.server_running().await.unwrap());
    assert!(tmux.list_running().await.unwrap().is_empty());
    assert!(!tmux.running_checked("agent").await.unwrap());
}

#[tokio::test]
async fn missing_tmux_binary_with_a_live_socket_refuses_to_read_as_stopped() {
    let Some(root) = isolated_tmux() else {
        return;
    };
    std::fs::create_dir_all(root.join("bin")).unwrap();
    let sockets = root
        .join("sockets")
        .join(format!("tmux-{}", nix::unistd::getuid().as_raw()));
    std::fs::create_dir_all(&sockets).unwrap();
    let listener = std::os::unix::net::UnixListener::bind(sockets.join("upgrading")).unwrap();
    let tmux = Tmux::new("upgrading");
    tmux.server_running().await.unwrap_err();
    tmux.running_checked("agent").await.unwrap_err();
    // A stale socket file refuses connections.
    drop(listener);
    assert!(sockets.join("upgrading").exists());
    assert!(!tmux.server_running().await.unwrap());
    assert!(!tmux.running_checked("agent").await.unwrap());
}

#[tokio::test]
async fn tmux_that_runs_but_cannot_list_still_refuses() {
    let Some(root) = isolated_tmux() else {
        return;
    };
    mock_tmux(&root, "printf 'protocol version mismatch' >&2\nexit 1\n");
    let tmux = Tmux::new("broken");
    tmux.server_running().await.unwrap_err();
    tmux.list_running().await.unwrap_err();
}
