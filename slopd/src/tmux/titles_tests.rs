use super::*;
use std::time::Duration;

#[tokio::test]
async fn title_order_survives_hook_reinstallation_and_other_sessions() {
    let socket = crate::test_support::TmuxSocket::new();
    let mut retained = Vec::new();
    for (name, sequence, expected) in [
        ("osc", "\\033]2;OSC shell title\\007", "OSC shell title"),
        (
            "window-then-pane",
            "\\033k~/git/slopworld\\033\\\\\\033]2;Current application title\\007",
            "Current application title",
        ),
        (
            "pane-then-window",
            "\\033kold shell\\033\\\\\\033]0;application\\007\\033knew shell\\033\\\\",
            "new shell",
        ),
        (
            "repeated-pane",
            "\\033]2;application\\007\\033kshell\\033\\\\\\033]2;application\\007",
            "application",
        ),
        ("empty-pane", "\\033kshell\\033\\\\\\033]0;\\007", ""),
        (
            "literal-pane",
            "\\033kshell\\033\\\\\\033]2;title ; #{pane_id} \"quoted\"\\007",
            "title ; #{pane_id} \"quoted\"",
        ),
        (
            "kitty-graphics",
            "\\033]2;Claude Code\\007\\033_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\\033\\\\\\033_Ga=d\\033\\\\",
            "",
        ),
        (
            "zsh",
            "\\033]2;localhost\\007\\033k~/git/slopworld\\033\\\\",
            "~/git/slopworld",
        ),
    ] {
        let name = format!("slopworld-title-{name}");
        let target = format!("{name}:.0");
        let tmux = Tmux::new(&socket.path);
        tmux.spawn(
            &name,
            "/tmp",
            80,
            24,
            &[
                "bash".into(),
                "-c".into(),
                format!("printf '{sequence}'; printf 'titles-ready'; read -r unused"),
            ],
            true,
        )
        .await
        .unwrap();
        // The marker confirms even empty or repeated titles were consumed.
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let titles = tokio::process::Command::new("tmux")
                    .args(["-S", &socket.path, "capture-pane", "-p", "-t", &target])
                    .output()
                    .await
                    .unwrap();
                assert!(titles.status.success());
                if String::from_utf8(titles.stdout)
                    .unwrap()
                    .contains("titles-ready")
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();

        tmux.ensure_server().await.unwrap();
        // tmux 3.7 cannot hold these titles; the attached reader's mirror marks them.
        if name.ends_with("-empty-pane") || name.ends_with("-literal-pane") {
            tmux.mark_title(&name, expected).await.unwrap();
        }
        assert_eq!(
            tmux.capture(&name, 0).await.unwrap().title,
            expected,
            "{name}"
        );
        retained.push((name, expected));
    }
    // Title sources must remain local to each window.
    let tmux = crate::tmux::Tmux::new(&socket.path);
    for (name, expected) in retained {
        assert_eq!(
            tmux.capture(&name, 0).await.unwrap().title,
            expected,
            "{name}"
        );
    }
}

#[tokio::test]
async fn a_title_mark_goes_stale_at_the_next_title_tmux_sees() {
    let socket = crate::test_support::TmuxSocket::new();
    let tmux = Tmux::new(&socket.path);
    tmux.ensure_server().await.unwrap();
    let name = "cleared";
    tmux.spawn(name, "/tmp", 80, 24, &["cat".into()], true)
        .await
        .unwrap();
    let title = || async { tmux.capture(name, 0).await.unwrap().title };

    // Write to the pane's tty, so tmux parses the sequence as application output.
    let target = format!("={name}:.0");
    // Text after each sequence shows when tmux has parsed it.
    let written = std::cell::Cell::new(0);
    let emit = |sequence: &'static str| {
        written.set(written.get() + 1);
        let marker = format!("<{}>", written.get());
        let tmux = &tmux;
        let path = socket.path.clone();
        let target = target.clone();
        async move {
            let tty = tokio::process::Command::new("tmux")
                .args(["-S", &path, "display", "-p", "-t", &target, "#{pane_tty}"])
                .output()
                .await
                .unwrap();
            let tty = String::from_utf8(tty.stdout).unwrap();
            std::fs::write(tty.trim(), format!("{sequence}{marker}")).unwrap();
            crate::test_support::pane_shows(tmux, name, &marker).await;
        }
    };

    emit("\x1bkshell\x1b\\\x1b]0;\x07").await;
    tmux.mark_title(name, "").await.unwrap();
    assert_eq!(title().await, "");

    // A later OSC title, even with format syntax, replaces the mark.
    emit("\x1b]2;a,b|x\x07").await;
    assert_eq!(title().await, "a,b|x");

    // A marked title is text: format syntax in it is not expanded.
    emit("\x1b]2;#{pane_id}\x07").await;
    tmux.mark_title(name, "#{pane_id}").await.unwrap();
    assert_eq!(title().await, "#{pane_id}");

    // A trailing `;` would end the tmux command and drop from the stored mark.
    emit("\x1b]2;# build;\x07").await;
    tmux.mark_title(name, "# build;").await.unwrap();
    assert_eq!(title().await, "# build;");

    emit("\x1b]0;\x07").await;
    tmux.mark_title(name, "").await.unwrap();
    assert_eq!(title().await, "");

    // So does a later window name.
    emit("\x1bknew\x1b\\").await;
    assert_eq!(title().await, "new");

    // Unmarking restores tmux's own answer.
    emit("\x1b]0;\x07").await;
    tmux.mark_title(name, "").await.unwrap();
    tmux.unmark_title(name).await.unwrap();
    let own = tmux.capture(name, 0).await.unwrap().title;
    assert!(own.is_empty() || own == "new", "{own}");
    // Marks follow spinner frames: each runs on the control client, never as a process.
    assert_eq!(
        tmux.commands
            .test
            .fallbacks
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
}

#[test]
fn only_servers_before_tmux_3_8_need_title_marks() {
    for (version, keeps) in [
        ("3.7", false),
        ("3.7c", false),
        ("3.8", true),
        ("3.8a", true),
        ("next-3.9", true),
        ("10.0", true),
        ("master", false),
        ("", false),
    ] {
        assert_eq!(server_keeps_titles(version), keeps, "{version}");
    }
}

#[tokio::test]
async fn titles_need_marks_only_until_the_server_is_known_to_keep_them() {
    let socket = crate::test_support::TmuxSocket::new();
    let tmux = Tmux::new(&socket.path);
    // Unprobed: assume the server may lose the title.
    assert!(tmux.title_needs_mark("Fix #42"));
    assert!(tmux.title_needs_mark(""));
    assert!(!tmux.title_needs_mark("plain"));
    tmux.ensure_server().await.unwrap();
    let version = tmux
        .run(&["display-message", "-p", "#{version}"])
        .await
        .unwrap();
    let keeps = server_keeps_titles(version.trim());
    assert_eq!(tmux.title_needs_mark("Fix #42"), !keeps, "{version}");
    assert_eq!(tmux.title_needs_mark(""), !keeps, "{version}");
    assert!(!tmux.title_needs_mark("plain"));
}
