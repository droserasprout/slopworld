use super::*;

fn layout(root: &Path) -> Layout {
    let dir = root.join("run/slopworld-librespot");
    Layout {
        fifo: dir.join("audio.ogg"),
        event: dir.join("event"),
        dir,
        system_cache: root.join("data/librespot"),
        audio_cache: root.join("cache/librespot"),
    }
}

#[test]
fn the_command_writes_passthrough_ogg_to_the_fifo_and_signs_in_on_the_terminal() {
    let layout = layout(Path::new("/r o'ot"));
    let command = words(&layout.command("SlopWorld (tank)")).remove(2);
    for part in [
        "librespot ",
        "--name 'SlopWorld (tank)'",
        "--backend pipe",
        "--device '/r o'\\''ot/run/slopworld-librespot/audio.ogg'",
        "--passthrough",
        "--bitrate 320",
        "--enable-oauth",
        "--oauth-port 0",
        "--onevent '/r o'\\''ot/run/slopworld-librespot/event'",
    ] {
        assert!(command.contains(part), "{part} missing from {command}");
    }
}

#[test]
fn prepare_makes_a_private_fifo_and_an_event_script_that_records_track_changes() {
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
    let root = tempfile::tempdir().unwrap();
    let layout = layout(root.path());
    layout.prepare().unwrap();
    // Repeating it keeps the FIFO.
    layout.prepare().unwrap();
    assert!(
        std::fs::metadata(&layout.fifo)
            .unwrap()
            .file_type()
            .is_fifo()
    );
    assert_eq!(
        std::fs::metadata(&layout.dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert!(!layout.signed_in());
    assert_eq!(
        std::fs::metadata(&layout.event)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    let script = std::fs::read_to_string(&layout.event).unwrap();
    assert!(script.starts_with("#!/bin/sh\n"));

    // Let `sh` read the script instead of executing it: a process another test forked
    // while `prepare` was writing holds the write descriptor until its own exec, and
    // executing the file before then fails with ETXTBSY. librespot runs it much later.
    let run = |event: &str| {
        let status = std::process::Command::new("sh")
            .arg(&layout.event)
            .env("PLAYER_EVENT", event)
            .env("TRACK_ID", "spotify:track:1")
            .env("NAME", "Song 'quoted'")
            .env("ARTISTS", "A\nB")
            .status()
            .unwrap();
        assert!(status.success());
    };
    run("playing");
    assert!(!layout.dir.join("track").exists());
    run("track_changed");
    let written = std::fs::read(layout.dir.join("track")).unwrap();
    assert_eq!(written, b"spotify:track:1\0Song 'quoted'\0A\nB\0");
}

#[test]
fn prepare_refuses_a_regular_file_where_the_fifo_goes() {
    let root = tempfile::tempdir().unwrap();
    let layout = layout(root.path());
    std::fs::create_dir_all(&layout.dir).unwrap();
    std::fs::write(&layout.fifo, b"").unwrap();
    assert!(layout.prepare().is_err());
}

/// The command as the daemon runs host commands: split into words, no shell.
fn words(command: &str) -> Vec<String> {
    crate::sandbox::shell_split(command).unwrap()
}

#[test]
fn the_command_runs_through_one_shell_word_that_tmux_cannot_split() {
    let argv = words(&layout(Path::new("/r o'ot")).command("SlopWorld (tank)"));
    assert_eq!(argv.len(), 3);
    assert_eq!(&argv[..2], ["sh", "-c"]);
    // tmux takes an argument ending in ';' as a command separator.
    assert!(argv.iter().all(|arg| !arg.ends_with(';')));
    assert!(argv[2].starts_with("librespot --name 'SlopWorld (tank)' "));
}

#[test]
fn a_failed_librespot_keeps_its_terminal_open_to_show_the_error() {
    let argv = words(&layout(Path::new("/root")).command("SlopWorld"));
    let (player, wrapper) = argv[2].split_once("; status=$?").unwrap();
    assert!(player.starts_with("librespot "));
    // Run the wrapper after a stand-in that fails: it reports the status and waits for
    // Enter (stdin is empty here, so `read` returns at once).
    let output = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("(exit 3); status=$?{wrapper}"))
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "\nlibrespot exited with status 3. Press Enter to close.\n"
    );
    let success = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("true; status=$?{wrapper}"))
        .output()
        .unwrap();
    assert!(success.stdout.is_empty());
}
