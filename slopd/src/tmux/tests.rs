use super::{CaptureMetadata, HostMetadata, clean_title, parse_host_metadata_rows};

#[test]
fn verbatim_paste_flag_follows_the_server_command_contract() {
    for (commands, expected) in [
        ("paste-buffer (pasteb) [-dpr] [-s separator]", false),
        ("paste-buffer (pasteb) [-dprS] [-s separator]", true),
        ("send-keys [-S]\npaste-buffer (pasteb) [-dpr]", false),
    ] {
        assert_eq!(super::input::paste_supports_verbatim(commands), expected);
    }
}

#[tokio::test]
async fn socket_fixture_stops_its_server_and_removes_its_directory() {
    for _ in 0..2 {
        let socket_owner = crate::test_support::TmuxSocket::new();
        let tmux = super::Tmux::new(&socket_owner.path);
        let directory = std::path::Path::new(&socket_owner.path)
            .parent()
            .unwrap()
            .to_owned();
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
        assert!(tmux.server_running().await.unwrap());

        drop(socket_owner);

        assert!(!directory.exists());
        assert!(!tmux.server_running().await.unwrap());
    }
}

#[tokio::test]
async fn emoji_modifier_widths_match_two_cell_sequences() {
    let socket_owner = crate::test_support::TmuxSocket::new();
    let socket = socket_owner.path.clone();
    let tmux = super::Tmux::new(&socket);
    tmux.run(&["new-session", "-d", "-s", "bootstrap", "sleep", "60"])
        .await
        .unwrap();
    tmux.ensure_server().await.unwrap();
    assert_eq!(
        tmux.run(&["show-options", "-s", "-v", "codepoint-widths[0]"])
            .await
            .unwrap()
            .trim(),
        super::EMOJI_MODIFIER_WIDTHS
    );
    tmux.run(&[
        "new-session",
        "-d",
        "-s",
        "handshake",
        "-x",
        "80",
        "-y",
        "12",
        "bash",
        "-c",
        "printf '🫱🏻‍🫲🏼'; read -r unused",
    ])
    .await
    .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        loop {
            let cursor = tmux
                .run(&["display-message", "-p", "-t", "handshake:", "#{cursor_x}"])
                .await
                .unwrap();
            if cursor.trim() == "2" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("tmux did not place the complete handshake in two cells");
}

struct PasteFixture {
    socket: String,
    dir: std::path::PathBuf,
}
impl Drop for PasteFixture {
    fn drop(&mut self) {
        drop(
            std::process::Command::new("tmux")
                .args(["-S", &self.socket, "kill-server"])
                .output(),
        );
        drop(std::fs::remove_dir_all(&self.dir));
    }
}

// Exercise the real transport against an isolated server, without a client.
#[tokio::test]
async fn paste_follows_the_current_application_mode() {
    use super::Tmux;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    let id = format!(
        "slop-paste-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let fixture = PasteFixture {
        dir: std::env::temp_dir().join(&id),
        socket: std::env::temp_dir()
            .join(&id)
            .join("socket")
            .to_str()
            .unwrap()
            .to_owned(),
    };
    std::fs::create_dir(&fixture.dir).unwrap();
    let payload = "hello λ 🦀\nsecond line\r\n\x1b[31m\t\x7f"
        .repeat(4096)
        .into_bytes();
    std::fs::write(
        fixture.dir.join("payload-length"),
        payload.len().to_string(),
    )
    .unwrap();
    let script = fixture.dir.join("receiver.py");
    // Enable and disable the mode in the same pane, as applications do on startup and exit.
    // A title marker after each mode sequence confirms tmux processed it (including on 3.4).
    // The raw receiver records every byte, including unexpected markers.
    std::fs::write(
        &script,
        r#"
import os, pathlib, select, time, tty
root = pathlib.Path(__file__).parent
tty.setraw(0)
for index, mode in enumerate((b'\x1b[?2004h', b'\x1b[?2004l')):
    ready = f"paste-ready-{index}".encode()
    os.write(1, mode + b"\x1b]2;" + ready + b"\x07")
    data = bytearray()
    expected = int((root / "payload-length").read_text()) + (12 if index == 0 else 0)
    deadline = time.monotonic() + 5
    while len(data) < expected:
        assert time.monotonic() < deadline, "incomplete paste"
        if select.select([0], [], [], 0.1)[0]:
            chunk = os.read(0, 65536)
            assert chunk, "unexpected EOF"
            data.extend(chunk)
    assert len(data) == expected, "extra paste bytes"
    if select.select([0], [], [], 0.2)[0]:
        assert not os.read(0, 65536), "extra paste bytes"
    pending = root / "pending"
    pending.write_bytes(data)
    pending.rename(root / str(index))
    while not (root / ('ack' + str(index))).exists():
        time.sleep(0.01)
"#,
    )
    .unwrap();
    let tmux = Tmux::new(&fixture.socket);
    tmux.run(&[
        "-f",
        "/dev/null",
        "new-session",
        "-d",
        "-s",
        "paste",
        "python3",
        script.to_str().unwrap(),
    ])
    .await
    .unwrap();
    for (index, enabled) in [true, false].into_iter().enumerate() {
        wait_for_pane_title(&tmux, &format!("paste-ready-{index}")).await;
        tmux.paste_bytes("paste", &payload).await.unwrap();
        let result = fixture.dir.join(index.to_string());
        tokio::time::timeout(Duration::from_secs(20), async {
            while !result.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("receiver did not finish paste");
        let expected = if enabled {
            [b"\x1b[200~".as_slice(), &payload, b"\x1b[201~"].concat()
        } else {
            payload.clone()
        };
        let received = std::fs::read(result).unwrap();
        assert!(
            received == expected,
            "paste bytes differ with mode {enabled}"
        );
        std::fs::write(fixture.dir.join(format!("ack{index}")), b"").unwrap();
    }
}

#[test]
fn pastes_lose_their_own_paste_markers_only() {
    let strip = super::input::without_paste_markers;
    assert_eq!(strip(b"a\x1b[201~b\x1b[200~c"), b"abc");
    // Removing the inner marker must not leave a new one.
    assert_eq!(strip(b"\x1b[20\x1b[201~1~x"), b"x");
    assert_eq!(strip(b"\x1b[2\x1b[20\x1b[200~0~01~x"), b"x");
    let other = b"\x1b[31mred\x1b[0m ~ \x1b[20~ 201~";
    assert_eq!(strip(other), other);
}

/// Copied text that closes the paste itself must not run in the user's shell.
#[tokio::test]
async fn pasted_text_cannot_leave_paste_mode_in_a_shell() {
    let socket = crate::test_support::TmuxSocket::new();
    let tmux = super::Tmux::new(&socket.path);
    let dir = std::path::Path::new(&socket.path).parent().unwrap();
    let shell = ["env", "PS1=ready> ", "bash", "--norc", "--noprofile", "-i"].map(String::from);
    tmux.spawn("shell", "/tmp", 80, 24, &shell, false)
        .await
        .unwrap();
    let screen_shows = async |text: &str| {
        tokio::time::timeout(std::time::Duration::from_secs(20), async {
            loop {
                let args = ["capture-pane", "-p", "-t", "shell:.0"];
                if tmux.run(&args).await.unwrap().contains(text) {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the shell never showed {text:?}"));
    };
    screen_shows("ready>").await;
    // The small paste goes through the control client, the large one through stdin.
    for (index, padding) in [0, 5000].into_iter().enumerate() {
        let ran = dir.join(format!("ran-{index}"));
        let text = format!(
            "echo {}\x1b[201~\ntouch {}\necho pasted-{index}",
            "x".repeat(padding),
            ran.display()
        );
        tmux.paste_bytes("shell", text.as_bytes()).await.unwrap();
        screen_shows(&format!("echo pasted-{index}")).await;
        assert!(!ran.exists(), "paste {index} ran a command");
        tmux.send_keys("shell", &["C-c".into()], false)
            .await
            .unwrap();
    }
}

async fn wait_for_pane_title(tmux: &super::Tmux, expected: &str) {
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        loop {
            let title = tmux
                .run(&["display-message", "-p", "-t", "paste:.0", "#{pane_title}"])
                .await
                .unwrap();
            if title.trim() == expected {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("receiver did not change paste mode");
}

#[test]
fn a_title_cannot_carry_an_escape() {
    // Remove the newline that display-message adds after the title.
    assert_eq!(clean_title("Add status labels\n"), "Add status labels");
    assert_eq!(clean_title("\x1b]0;other\x07here"), "here");
    assert_eq!(
        clean_title("opus\x1b_Gi=31;image\x1b\\ ready"),
        "opus ready"
    );
    assert_eq!(clean_title(""), "");
}

#[test]
fn a_kitty_graphics_command_is_no_title() {
    assert_eq!(clean_title("Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\n"), "");
    assert_eq!(clean_title("Ga=d"), "");
    assert_eq!(clean_title("Gi=1 is a title"), "Gi=1 is a title");
    assert_eq!(clean_title("Git=fine"), "Git=fine");
}

#[test]
fn capture_metadata_preserves_titles_and_parses_numeric_flags() {
    assert_eq!(
        CaptureMetadata::parse("1 12 3 1 0 1 0 0 1 0 underline 0 1 9 0 1 1 fix the thing\n"),
        CaptureMetadata {
            bracketed_paste: true,
            cx: 12,
            cy: 3,
            alt_screen: true,
            mouse: super::MouseModes {
                button: true,
                sgr: true,
                ..Default::default()
            },
            modes: super::ScreenModes {
                cursor_visible: false,
                cursor_shape: Some(super::CursorShape::Underline),
                cursor_blinking: false,
                scroll_region: Some((1, 9)),
                autowrap: false,
                insert: true,
                origin: true,
            },
            title: "fix the thing".into(),
        }
    );
    assert_eq!(
        CaptureMetadata::parse("0 12 3 0 0 0 0 0 0 1 default 0 0 23 1 0 0 vim\n"),
        CaptureMetadata {
            cx: 12,
            cy: 3,
            modes: super::ScreenModes {
                scroll_region: Some((0, 23)),
                ..Default::default()
            },
            title: "vim".into(),
            ..Default::default()
        }
    );
    assert_eq!(
        CaptureMetadata::parse("0 0 0 0 0 0 0 0 0 1 bar 1 0 23 1 0 0 \n").modes,
        super::ScreenModes {
            cursor_shape: Some(super::CursorShape::Bar),
            cursor_blinking: true,
            scroll_region: Some((0, 23)),
            ..Default::default()
        }
    );
    assert_eq!(CaptureMetadata::parse(""), CaptureMetadata::default());
    assert_eq!(
        CaptureMetadata::parse("0 bad bad 0 bad bad bad bad bad bad bad bad bad bad bad bad bad "),
        CaptureMetadata::default()
    );
}

#[test]
fn host_metadata_parses_path_and_command_from_one_answer() {
    assert_eq!(
        parse_host_metadata("10:/work/repo4:bash\n"),
        Some(HostMetadata {
            path: Some("/work/repo".into()),
            command: Some("bash".into()),
        })
    );
    assert_eq!(
        parse_host_metadata("10:/work/repo16:python -m server\n"),
        Some(HostMetadata {
            path: Some("/work/repo".into()),
            command: Some("python -m server".into()),
        })
    );
}

#[test]
fn host_metadata_keeps_fields_independent_and_rejects_empty_answers() {
    assert_eq!(
        parse_host_metadata("10:/work/repo0:\n"),
        Some(HostMetadata {
            path: Some("/work/repo".into()),
            command: None,
        })
    );
    assert_eq!(
        parse_host_metadata("0:6:python\n"),
        Some(HostMetadata {
            path: None,
            command: Some("python".into()),
        })
    );
    assert_eq!(parse_host_metadata("0:0:\n"), None);
    assert_eq!(parse_host_metadata(""), None);
}

#[tokio::test]
async fn host_metadata_batch_matches_target_panes_across_windows() {
    let socket_owner = crate::test_support::TmuxSocket::new();
    let tmux = super::Tmux::new(&socket_owner.path);
    tmux.run(&[
        "-f",
        "/dev/null",
        "new-session",
        "-d",
        "-s",
        "first",
        "-c",
        "/",
        "--",
        "sleep",
        "60",
    ])
    .await
    .unwrap();
    tmux.run(&[
        "split-window",
        "-t",
        "first:0",
        "-c",
        "/tmp",
        "--",
        "sleep",
        "60",
    ])
    .await
    .unwrap();
    tmux.run(&[
        "new-window",
        "-d",
        "-t",
        "first:1",
        "-c",
        "/tmp",
        "--",
        "sleep",
        "60",
    ])
    .await
    .unwrap();
    tmux.run(&[
        "new-session",
        "-d",
        "-s",
        "second",
        "-c",
        "/tmp",
        "--",
        "sleep",
        "60",
    ])
    .await
    .unwrap();

    // Creating a pane acknowledges the fork, not the child's exec. Comparing
    // snapshots before all children exec can observe "tmux" and then "sleep".
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        loop {
            let commands = tmux
                .run(&["list-panes", "-a", "-F", "#{pane_current_command}"])
                .await
                .unwrap();
            if commands.lines().count() == 4 && commands.lines().all(|name| name == "sleep") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("metadata fixture processes did not finish starting");

    for window in ["first:0", "first:1"] {
        tmux.run(&["select-window", "-t", window]).await.unwrap();
        let rows = tmux.current_host_metadata_all().await.unwrap();
        assert_eq!(rows.len(), 2, "one row per session, not per pane/window");
        for name in ["first", "second"] {
            let original = tmux.run(&[
                    "display-message", "-p", "-t", &format!("{name}:.0"),
                    "#{n:pane_current_path}:#{pane_current_path}#{n:pane_current_command}:#{pane_current_command}",
                ]).await.unwrap();
            assert_eq!(
                rows.get(name),
                parse_host_metadata(original.trim_end_matches('\n')).as_ref()
            );
        }
    }
    tmux.run(&["kill-session", "-t", "second"]).await.unwrap();
    let rows = tmux.current_host_metadata_all().await.unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows.contains_key("first"));
}

#[test]
fn host_metadata_rows_are_framed_and_mapped_by_session() {
    let first_path = "/work:repo\nwith-newline";
    let first_command = "python -m server";
    let second_command = "bash\n";
    let output = format!(
        "{}:{}{}:{}{}:{}\n{}:{}{}:{}{}:{}\n",
        "first".len(),
        "first",
        first_path.len(),
        first_path,
        first_command.len(),
        first_command,
        "second".len(),
        "second",
        0,
        "",
        second_command.len(),
        second_command,
    );
    let rows = parse_host_metadata_rows(output.as_bytes()).unwrap();
    assert_eq!(
        rows.get("first"),
        Some(&HostMetadata {
            path: Some(first_path.into()),
            command: Some(first_command.into()),
        })
    );
    assert_eq!(
        rows.get("second"),
        Some(&HostMetadata {
            path: None,
            command: Some(second_command.into()),
        })
    );
}

#[test]
fn host_metadata_parses_length_framed_fields_with_delimiters() {
    let path = "/work\trepo\nç";
    let command = "python\t-x\n";
    let answer = format!("{}:{}{}:{}\n", path.len(), path, command.len(), command);
    assert_eq!(
        parse_host_metadata(&answer),
        Some(HostMetadata {
            path: Some(path.into()),
            command: Some(command.into()),
        })
    );
}

/// One session's answer, parsed as the batch parses it.
fn parse_host_metadata(metadata: &str) -> Option<HostMetadata> {
    let row = format!("1:x{metadata}");
    parse_host_metadata_rows(row.as_bytes())?.remove("x")
}

#[test]
fn host_metadata_values_that_are_not_utf8_do_not_fail_the_batch() {
    let mut output = Vec::new();
    // A path and a command that are not UTF-8, framed by their byte lengths.
    output.extend_from_slice(b"5:latin9:/tmp/lat\xe9");
    output.extend_from_slice(b"4:sl\xe9p\n");
    // A session that is not one of ours.
    output.extend_from_slice(b"4:n\xe9w!5:/work4:bash\n");
    output.extend_from_slice(b"4:good5:/work4:bash\n");
    let rows = parse_host_metadata_rows(&output).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows.get("latin"),
        Some(&HostMetadata {
            path: None,
            command: Some("sl\u{FFFD}p".into()),
        })
    );
    assert_eq!(
        rows.get("good"),
        Some(&HostMetadata {
            path: Some("/work".into()),
            command: Some("bash".into()),
        })
    );
}

#[tokio::test]
async fn host_metadata_batch_survives_a_pane_in_a_folder_that_is_not_utf8() {
    use std::os::unix::ffi::OsStrExt;
    let fixture = crate::test_support::fixture("tmux-latin-cwd");
    // tmux reports the resolved directory.
    let dir = fixture.canonicalize().unwrap();
    let latin = dir.join(std::ffi::OsStr::from_bytes(b"lat\xe9"));
    std::fs::create_dir(&latin).unwrap();
    let socket_owner = crate::test_support::TmuxSocket::new();
    let tmux = super::Tmux::new(&socket_owner.path);
    let fixture_dir = dir.to_str().unwrap();
    tmux.run(&[
        "-f",
        "/dev/null",
        "new-session",
        "-d",
        "-s",
        "good",
        "-c",
        fixture_dir,
        "--",
        "sleep",
        "60",
    ])
    .await
    .unwrap();
    // tmux takes no path that is not UTF-8 here, so the pane's process moves there itself.
    tmux.run(&[
        "new-session",
        "-d",
        "-s",
        "latin",
        "-c",
        fixture_dir,
        "--",
        "sh",
        "-c",
        r#"cd "$(printf 'lat\351')" && exec sleep 60"#,
    ])
    .await
    .unwrap();

    let rows = tokio::time::timeout(std::time::Duration::from_secs(20), async {
        loop {
            // tmux reads a value once for its length and again for itself: a row does not
            // parse while its shell moves or executes, and the next look does.
            if let Ok(rows) = tmux.current_host_metadata_all().await
                && rows.get("latin").and_then(|row| row.command.as_deref()) == Some("sleep")
                && rows.get("good").and_then(|row| row.command.as_deref()) == Some("sleep")
            {
                break rows;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("both panes report their metadata");
    assert_eq!(rows["latin"].path, None);
    assert_eq!(rows["good"].path.as_deref(), Some(fixture_dir));
}

#[tokio::test]
async fn pane_death_detaches_capture_but_retains_status_and_final_output() {
    use crate::tmux::Tmux;
    let root = crate::test_support::fixture("exit-capture");
    let tmux = Tmux::new(root.join("socket").to_string_lossy().into_owned());
    tmux.spawn_sleeping("worker", "2147483647").await.unwrap();
    tmux.retain_exit("worker").await.unwrap();
    let name = "worker";
    let (mut client, master) = tmux.control_attach(name, 80, 24).unwrap();
    let drain = std::thread::spawn(move || {
        use std::io::Read;
        let mut master = master;
        let mut data = Vec::new();
        drop(master.read_to_end(&mut data));
        data
    });
    // Wait for attachment before replacing the placeholder, including its -k path.
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        loop {
            if !tmux
                .run(&["list-clients", "-t", name])
                .await
                .unwrap()
                .is_empty()
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(tmux.pane_exit(name).await.unwrap().is_none());
    tmux.start_command(
        name,
        "/tmp",
        &[
            "bash".into(),
            "-c".into(),
            "printf 'fatal bootstrap evidence'; exit 7".into(),
        ],
    )
    .await
    .unwrap();
    let status = tokio::time::timeout(std::time::Duration::from_secs(20), client.wait())
        .await
        .unwrap()
        .unwrap();
    assert!(status.success());
    drop(drain.join().unwrap());
    let exit = tmux.pane_exit(name).await.unwrap().unwrap();
    assert!(exit.contains("exit status 7"), "{exit}");
    assert!(
        tmux.capture(name, 200)
            .await
            .unwrap()
            .lines
            .iter()
            .any(|line| line.contains("fatal bootstrap evidence"))
    );
    tmux.kill(name).await.unwrap();
    drop(tmux.run(&["kill-server"]).await);
}

#[tokio::test]
async fn missing_pane_status_is_not_a_live_process_and_empty_server_lists_no_sessions() {
    let socket = crate::test_support::TmuxSocket::new();
    let tmux = super::Tmux::new(&socket.path);
    tmux.ensure_server().await.unwrap();
    tmux.spawn(
        "survivor",
        "/tmp",
        80,
        24,
        &["sleep".into(), "60".into()],
        true,
    )
    .await
    .unwrap();
    tmux.pane_exit("missing").await.unwrap_err();
    assert!(tmux.pane_exit("survivor").await.unwrap().is_none());
    assert_eq!(tmux.list_checked().await.unwrap(), vec!["survivor"]);
    tmux.kill("survivor").await.unwrap();
    assert!(tmux.list_checked().await.unwrap().is_empty());
    tmux.pane_exit("survivor").await.unwrap_err();
}

/// The operator's tmux.conf (for example `pane-base-index 1`, which breaks every
/// `=name:.0` target) must never reach the private server, whichever command starts it.
#[tokio::test]
async fn private_server_loads_no_operator_tmux_config() {
    let config_files = async |tmux: &super::Tmux| {
        let shown = tmux
            .run(&["display-message", "-p", "#{config_files}"])
            .await;
        shown.unwrap().trim().to_owned()
    };

    let started = crate::test_support::TmuxSocket::new();
    let tmux = super::Tmux::new(&started.path);
    tmux.ensure_server().await.unwrap();
    assert_eq!(config_files(&tmux).await, "/dev/null");

    // A client command that happens to start the server reads no config either.
    let implicit = crate::test_support::TmuxSocket::new();
    let tmux = super::Tmux::new(&implicit.path);
    tmux.run(&["new-session", "-d", "-s", "implicit", "sleep", "60"])
        .await
        .unwrap();
    assert_eq!(config_files(&tmux).await, "/dev/null");
}

#[tokio::test]
async fn send_keys_rejects_command_separators_before_sending_named_keys() {
    let socket = crate::test_support::TmuxSocket::new();
    let tmux = super::Tmux::new(&socket.path);
    tmux.run(&["-f", "/dev/null", "new-session", "-d", "-s", "keys", "cat"])
        .await
        .unwrap();
    let marker = std::path::Path::new(&socket.path).with_file_name("injected");
    for separator in [";", ";;", "Enter;", "\\;"] {
        tmux.send_keys(
            "keys",
            &[
                separator.into(),
                "run-shell".into(),
                format!("touch '{}'", marker.display()),
            ],
            false,
        )
        .await
        .unwrap_err();
        assert!(!marker.exists(), "named keys executed a host command");
    }
    tmux.send_keys("keys", &[";".into(), "kill-server".into()], false)
        .await
        .unwrap_err();
    tmux.send_keys(
        "keys",
        &["must-not-arrive".into(), ";;".into(), "kill-server".into()],
        false,
    )
    .await
    .unwrap_err();
    assert!(tmux.server_running().await.unwrap());
    assert!(
        tmux.run(&["capture-pane", "-p", "-t", "keys:.0"])
            .await
            .unwrap()
            .trim()
            .is_empty(),
        "a rejected batch must not deliver any keys"
    );
}

#[tokio::test]
async fn send_keys_delivers_literal_data_and_named_keys_in_order() {
    // Raw input distinguishes exact bytes (C0 too, in `kill` on the control line), named-key
    // translation, and unwanted bracketed-paste wrappers, in both application paste modes.
    for bracketed in [false, true] {
        let socket = crate::test_support::TmuxSocket::new();
        let root = std::path::Path::new(&socket.path).parent().unwrap();
        let tmux = super::Tmux::new(&socket.path);
        let script = root.join("receiver.py");
        std::fs::write(
            &script,
            r#"
import os, pathlib, select, sys, time, tty
root = pathlib.Path(__file__).parent
tty.setraw(0)
os.write(1, b'\x1b[?2004h' if sys.argv[1] == 'true' else b'\x1b[?2004l')
(root / 'ready').touch()
data = bytearray()
deadline = time.monotonic() + 10
while not data.endswith(b'\x03'):
    assert time.monotonic() < deadline, 'incomplete input'
    if select.select([0], [], [], 0.1)[0]:
        chunk = os.read(0, 65536)
        assert chunk, 'unexpected EOF'
        data.extend(chunk)
(root / 'pending').write_bytes(data)
(root / 'pending').rename(root / 'received')
time.sleep(60)
"#,
        )
        .unwrap();
        tmux.run(&[
            "-f",
            "/dev/null",
            "new-session",
            "-d",
            "-s",
            "keys",
            "python3",
            script.to_str().unwrap(),
            if bracketed { "true" } else { "false" },
        ])
        .await
        .unwrap();
        wait_for_input_file(&root.join("ready")).await;
        // File readiness alone does not prove tmux consumed the mode sequence.
        tokio::time::timeout(std::time::Duration::from_secs(20), async {
            while tmux.capture("keys", 1).await.unwrap().bracketed_paste != bracketed {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("tmux did not observe the application's paste mode");

        tmux.send_keys("keys", &[], true).await.unwrap();
        tmux.send_keys("keys", &["".into(), "".into()], true)
            .await
            .unwrap();
        let marker = root.join("injected");
        let attack = vec![
            ";".into(),
            "run-shell".into(),
            format!("touch '{}'", marker.display()),
        ];
        tmux.send_keys("keys", &attack, true).await.unwrap();
        let kill = vec![";".into(), "kill-server\x1b[A\t\x7f\x01\x08λ\r\n;".into()];
        tmux.send_keys("keys", &kill, true).await.unwrap();
        let text = vec![
            "\x1b[13;2u\t\x7f".into(),
            "-hello --help ;; \\; λ 🦀\r\n".repeat(4096),
            "Enter".into(),
            "".into(),
            "tail".into(),
        ];
        tmux.send_keys("keys", &text, true).await.unwrap();
        tmux.send_keys(
            "keys",
            &["Enter", "Up", "Down", "Left", "Right", "S-Enter", "C-c"].map(String::from),
            false,
        )
        .await
        .unwrap();
        wait_for_input_file(&root.join("received")).await;
        let expected = [
            attack.concat().as_bytes(),
            kill.concat().as_bytes(),
            text.concat().as_bytes(),
            b"\r\x1b[A\x1b[B\x1b[D\x1b[C\x1b[13;2u\x03",
        ]
        .concat();
        assert!(
            std::fs::read(root.join("received")).unwrap() == expected,
            "input bytes or ordering changed with bracketed paste {bracketed}"
        );
        assert!(!marker.exists(), "literal keys executed a host command");
        assert!(tmux.server_running().await.unwrap());
        assert_eq!(
            tmux.commands
                .test
                .fallbacks
                .load(std::sync::atomic::Ordering::SeqCst),
            0
        );
    }
}

#[tokio::test]
async fn typed_text_sends_no_buffer_notifications_to_other_control_clients() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

    let socket = crate::test_support::TmuxSocket::new();
    let tmux = super::Tmux::new(&socket.path);
    tmux.spawn("typed", "/tmp", 80, 24, &["cat".into()], false)
        .await
        .unwrap();
    tmux.spawn("watched", "/tmp", 80, 24, &["cat".into()], false)
        .await
        .unwrap();
    // Another session's pane reader: tmux tells every control client of buffer changes.
    let mut reader = tokio::process::Command::new("tmux")
        .args(tmux.socket_args())
        .args([
            "-C",
            "attach-session",
            "-f",
            "ignore-size",
            "-t",
            "=watched",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut stdin = reader.stdin.take().unwrap();
    let mut lines = tokio::io::BufReader::new(reader.stdout.take().unwrap()).lines();
    stdin
        .write_all(b"display-message -p reader-ready\n")
        .await
        .unwrap();
    read_control_until(&mut lines, "reader-ready").await;

    // Text with control bytes pastes from a buffer instead (`send_text`), so typed text
    // here is printable, as the browser sends it.
    for key in ["a", "b;", "c d"] {
        tmux.send_keys("typed", &[key.into()], true).await.unwrap();
    }
    stdin
        .write_all(b"display-message -p typed-done\n")
        .await
        .unwrap();
    let seen = read_control_until(&mut lines, "typed-done").await;
    assert!(
        !seen.iter().any(|line| line.starts_with("%paste-buffer")),
        "typed text touched a tmux buffer: {seen:?}"
    );
    assert_eq!(
        tmux.commands
            .test
            .fallbacks
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    let buffers = tmux.run(&["list-buffers", "-F", "#{buffer_name}"]).await;
    assert_eq!(buffers.unwrap().trim(), "");
}

/// Control-mode lines up to the one that is exactly `marker`.
async fn read_control_until(
    lines: &mut tokio::io::Lines<tokio::io::BufReader<tokio::process::ChildStdout>>,
    marker: &str,
) -> Vec<String> {
    let mut seen = Vec::new();
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while let Some(line) = lines.next_line().await.unwrap() {
            if line == marker {
                return;
            }
            seen.push(line);
        }
        panic!("control reader closed before {marker}");
    })
    .await
    .expect("control reader did not answer");
    seen
}

async fn wait_for_input_file(path: &std::path::Path) {
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while !path.exists() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("raw input receiver did not reach the expected stage");
}

#[test]
fn shift_enter_preserves_legacy_agents_and_negotiated_shells() {
    for shell in ["zsh", "-zsh", "/bin/bash", "fish"] {
        assert_eq!(super::input::shift_enter_key("VT10x", shell), "Enter");
        for mode in ["Ext 1", "Ext 2"] {
            assert_eq!(super::input::shift_enter_key(mode, shell), "S-Enter");
        }
    }
    for agent in ["codex", "claude", "pi", "python3"] {
        assert_eq!(super::input::shift_enter_key("VT10x", agent), "\x1b[13;2u");
        assert_eq!(super::input::shift_enter_key("Ext 2", agent), "S-Enter");
    }
}

#[tokio::test]
async fn shift_enter_and_literal_controls_follow_shell_keyboard_mode_changes() {
    // bash is a test dependency; also exercise the reported zsh case when installed.
    for shell in ["bash", "zsh"] {
        if shell == "zsh"
            && std::process::Command::new(shell)
                .arg("--version")
                .output()
                .is_err()
        {
            continue;
        }
        for format in ["csi-u", "xterm"] {
            let socket = crate::test_support::TmuxSocket::new();
            let root = std::path::Path::new(&socket.path).parent().unwrap();
            let script = root.join("receiver.sh");
            std::fs::write(
                &script,
                r#"
cd -- "$1"
stty raw -echo
for index in 0 1 2; do
    if [ "$index" = 1 ]; then
        printf '\033[>4;2m'
    else
        printf '\033[>4;0m'
    fi
    printf '\033]2;shift-ready-%s\007' "$index"
    IFS= read -r -d '|' data
    printf '%s' "$data" > pending
    mv pending "received-$index"
done
IFS= read -r data
"#,
            )
            .unwrap();
            let tmux = super::Tmux::new(&socket.path);
            tmux.run(&[
                "-f",
                "/dev/null",
                "new-session",
                "-d",
                "-s",
                "paste",
                shell,
                script.to_str().unwrap(),
                root.to_str().unwrap(),
            ])
            .await
            .unwrap();
            tmux.run(&["set-option", "-s", "extended-keys", "on"])
                .await
                .unwrap();
            tmux.run(&["set-option", "-s", "extended-keys-format", format])
                .await
                .unwrap();
            for index in 0..3 {
                wait_for_pane_title(&tmux, &format!("shift-ready-{index}")).await;
                assert_eq!(
                    tmux.run(&[
                        "display-message",
                        "-p",
                        "-t",
                        "paste:.0",
                        "#{pane_key_mode}:#{pane_current_command}"
                    ])
                    .await
                    .unwrap()
                    .trim(),
                    format!("{}:{shell}", if index == 1 { "Ext 2" } else { "VT10x" }),
                    "{shell} {format} stage {index}"
                );
                tmux.send_keys("paste", &["a", "S-Enter", "b"].map(String::from), false)
                    .await
                    .unwrap();
                // Literal text keeps its control bytes in every key mode.
                tmux.send_keys("paste", &["c\x01".into()], true)
                    .await
                    .unwrap();
                tmux.paste_buffer("paste", b"|", false).await.unwrap();
                let received = root.join(format!("received-{index}"));
                wait_for_input_file(&received).await;
                let received = std::fs::read(received).unwrap();
                if index != 1 {
                    // Shell read builtins may restore ICRNL while reading. Both are
                    // plain Enter; neither may contain the CSI-u suffix reported by zsh.
                    assert!(
                        matches!(received.as_slice(), b"a\rbc\x01" | b"a\nbc\x01"),
                        "{shell} {format} stage {index}: {received:?}"
                    );
                    continue;
                }
                let expected = match (index, format) {
                    (1, "csi-u") => b"a\x1b[13;2ubc\x01".as_slice(),
                    (1, _) => b"a\x1b[27;2;13~bc\x01".as_slice(),
                    _ => b"a\rbc\x01".as_slice(),
                };
                assert_eq!(received, expected, "{shell} {format} stage {index}");
            }
        }
    }
}

#[tokio::test]
async fn literal_input_starting_with_dashes_reaches_the_pane() {
    let socket = crate::test_support::TmuxSocket::new();
    let tmux = super::Tmux::new(&socket.path);
    tmux.spawn("literal", "/tmp", 80, 24, &["cat".into()], false)
        .await
        .unwrap();
    for text in ["-hello", "--help"] {
        tmux.send_keys("literal", &[text.into()], true)
            .await
            .unwrap();
        tmux.send_keys("literal", &["Enter".into()], false)
            .await
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(20), async {
            loop {
                let screen = tmux
                    .run(&["capture-pane", "-p", "-t", "literal:.0"])
                    .await
                    .unwrap();
                if screen.contains(text) {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }
}

#[test]
fn followup_foreground_rejects_shells_dead_panes_and_missing_metadata() {
    for value in [
        "0|bash",
        "0|/bin/zsh",
        "0|-fish",
        "1|codex",
        "",
        "0|",
        "missing|codex",
    ] {
        assert!(!super::pane::agent_input_active(value), "{value}");
    }
    for value in ["0|codex\n", "0|claude", "0|node"] {
        assert!(super::pane::agent_input_active(value), "{value}");
    }
}

#[tokio::test]
async fn checked_existence_answers_only_from_a_running_server() {
    let socket = crate::test_support::TmuxSocket::new();
    let tmux = super::Tmux::new(socket.path.clone());
    // No server yet: tmux cannot confirm that the session is absent.
    tmux.exists_checked("agent").await.unwrap_err();
    tmux.ensure_server().await.unwrap();
    assert!(!tmux.exists_checked("agent").await.unwrap());
    tmux.spawn("agent", "/tmp", 80, 24, &["cat".into()], false)
        .await
        .unwrap();
    assert!(tmux.exists_checked("agent").await.unwrap());
    // A listing that fails is not evidence of absence.
    tmux.fail_next_list_for_test();
    tmux.exists_checked("agent").await.unwrap_err();
    assert!(tmux.exists_checked("agent").await.unwrap());
}

async fn spawn_sleeper(tmux: &super::Tmux, name: &str) {
    tmux.spawn_sleeping(name, "2147483647").await.unwrap();
}

#[tokio::test]
async fn option_and_hook_targets_reach_only_the_named_session() {
    let socket = crate::test_support::TmuxSocket::new();
    let tmux = super::Tmux::new(socket.path.clone());
    tmux.ensure_server().await.unwrap();
    spawn_sleeper(&tmux, "zsh").await;
    spawn_sleeper(&tmux, "0").await;
    spawn_sleeper(&tmux, "proj-zsh").await;
    // Panes can rename their window (`ESC k`). In the newest (current) session,
    // pane-typed commands look for a window called `zsh` (or index 0) first.
    tmux.run(&["rename-window", "-t", "=proj-zsh:", "zsh"])
        .await
        .unwrap();

    for name in ["zsh", "0"] {
        let option = format!("@slopworld_test_{name}");
        tmux.set_option(name, &option, "mine").await.unwrap();
        assert_eq!(tmux.option(name, &option).await.as_deref(), Some("mine"));
        assert_eq!(tmux.option("proj-zsh", &option).await, None);
    }
    tmux.set_activity("zsh", crate::session::State::Working, 7)
        .await
        .unwrap();
    assert!(tmux.activity("zsh").await.is_some());
    assert!(tmux.activity("proj-zsh").await.is_none());

    tmux.retain_exit("zsh").await.unwrap();
    for (name, installed) in [("zsh", true), ("proj-zsh", false)] {
        let hooks = tmux
            .run(&["show-hooks", "-t", &format!("={name}:"), "pane-died"])
            .await
            .unwrap();
        assert_eq!(
            hooks.contains("detach-client"),
            installed,
            "{name}: {hooks}"
        );
    }
}

#[tokio::test]
async fn session_targets_never_fall_back_to_a_prefix_sibling() {
    let socket = crate::test_support::TmuxSocket::new();
    let tmux = super::Tmux::new(socket.path.clone());
    tmux.ensure_server().await.unwrap();
    spawn_sleeper(&tmux, "a-2").await;
    spawn_sleeper(&tmux, "a").await;
    let sibling = tmux.pane_pid("a-2").await.unwrap();
    tmux.run(&["kill-session", "-t", "=a"]).await.unwrap();

    tmux.pane_exit("a").await.unwrap_err();
    assert_eq!(tmux.pane_pid("a").await, None);
    assert!(tmux.capture("a", 10).await.is_err());
    tmux.send_keys("a", &["x".into()], false).await.unwrap_err();
    tmux.send_bytes("a", b"x").await.unwrap_err();
    tmux.paste_bytes("a", b"x").await.unwrap_err();
    tmux.start_command("a", "/tmp", &["true".into()])
        .await
        .unwrap_err();
    tmux.set_option("a", "@slopworld_test", "x")
        .await
        .unwrap_err();
    tmux.resize("a", 100, 30).await.unwrap_err();
    tmux.kill("a").await.unwrap_err();

    assert_eq!(tmux.list_checked().await.unwrap(), vec!["a-2"]);
    assert_eq!(tmux.pane_pid("a-2").await, Some(sibling));
    assert_eq!(tmux.option("a-2", "@slopworld_test").await, None);
    assert_eq!(tmux.size("a-2").await, Some((80, 24)));
}

#[tokio::test]
async fn host_metadata_keeps_non_ascii_paths_without_a_utf8_locale() {
    let Some(_root) = crate::test_support::isolated_with_env(|command, _| {
        command
            .env_remove("LANG")
            .env_remove("LC_ALL")
            .env_remove("LC_CTYPE");
    }) else {
        return;
    };
    let socket = crate::test_support::TmuxSocket::new();
    let directory = std::path::Path::new(&socket.path)
        .with_file_name("日本")
        .to_str()
        .unwrap()
        .to_owned();
    std::fs::create_dir(&directory).unwrap();
    let tmux = super::Tmux::new(socket.path.clone());
    tmux.ensure_server().await.unwrap();
    tmux.spawn(
        "host",
        &directory,
        80,
        24,
        &["sleep".into(), "2147483647".into()],
        true,
    )
    .await
    .unwrap();
    let rows = tmux.current_host_metadata_all().await.unwrap();
    assert_eq!(rows["host"].path.as_deref(), Some(directory.as_str()));
}

/// Read the pane's start directory and arguments once its command has written them.
async fn read_launch_report(path: &std::path::Path) -> Vec<String> {
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        loop {
            if let Ok(report) = std::fs::read_to_string(path)
                && report.ends_with("end\n")
            {
                return report.lines().map(str::to_owned).collect();
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the pane did not report its launch")
}

#[tokio::test]
async fn start_directories_and_argv_reach_the_pane_without_tmux_syntax() {
    let socket = crate::test_support::TmuxSocket::new();
    let root = std::fs::canonicalize(std::path::Path::new(&socket.path).parent().unwrap()).unwrap();
    // tmux format-expands -c: `#(...)` would run a job on the server, outside any
    // sandbox, and `##`, `#H` or `#{...}` would send the pane to $HOME instead.
    let placeholder = root.join("w#(true)#H##{session_id}#;");
    let started = root.join("h#");
    for directory in [&placeholder, &started] {
        std::fs::create_dir(directory).unwrap();
    }
    let report = |name: &str| -> Vec<String> {
        // A trailing `;` ends a tmux command even after `--`.
        vec![
            "sh".into(),
            "-c".into(),
            "{ pwd -P; printf '%s\\n' \"$@\"; echo end; } > \"$0\"; exec sleep 2147483647".into(),
            root.join(name).to_str().unwrap().to_owned(),
            "a;".into(),
            "last;".into(),
        ]
    };
    let tmux = super::Tmux::new(socket.path.clone());
    tmux.spawn(
        "paths",
        placeholder.to_str().unwrap(),
        80,
        24,
        &report("spawned"),
        false,
    )
    .await
    .unwrap();
    assert_eq!(
        read_launch_report(&root.join("spawned")).await,
        [placeholder.to_str().unwrap(), "a;", "last;", "end"]
    );

    tmux.start_command("paths", started.to_str().unwrap(), &report("started"))
        .await
        .unwrap();
    assert_eq!(
        read_launch_report(&root.join("started")).await,
        [started.to_str().unwrap(), "a;", "last;", "end"]
    );
}

#[test]
fn start_directories_escape_format_and_command_syntax() {
    assert_eq!(super::start_directory("/w/plain"), "/w/plain");
    assert_eq!(super::start_directory("/w/x#(id)"), "/w/x##(id)");
    assert_eq!(super::start_directory("/w/fix##12#H"), "/w/fix####12##H");
    assert_eq!(super::start_directory("/w/a#;"), r"/w/a##\;");
    assert_eq!(super::literal("a;b"), "a;b");
    assert_eq!(super::literal(";"), r"\;");
}
