use super::*;
use std::path::{Path, PathBuf};

#[test]
fn themes_are_request_local_and_preserve_command_arguments() {
    for (command, kind, theme, expected) in [
        (
            "batcat --color=always -- %s",
            "bat",
            "ansi",
            vec!["batcat", "--color=always", "--theme=ansi", "--", "%s"],
        ),
        (
            "highlight --out-format=xterm256 %s",
            "highlight",
            "base16/monokai",
            vec![
                "highlight",
                "--out-format=xterm256",
                "--style=base16/monokai",
                "%s",
            ],
        ),
        (
            "pygmentize -f terminal256 -O style=monokai",
            "pygments",
            "friendly",
            vec![
                "pygmentize",
                "-f",
                "terminal256",
                "-O",
                "style=monokai",
                "-P",
                "style=friendly",
            ],
        ),
        (
            "'/opt/my tools/bat' --color=always -- %s",
            "bat",
            "Monokai Extended",
            vec![
                "/opt/my tools/bat",
                "--color=always",
                "--theme=Monokai Extended",
                "--",
                "%s",
            ],
        ),
    ] {
        assert_eq!(
            themed_command(command, kind, "").unwrap().argv,
            crate::sandbox::shell_split(command).unwrap()
        );
        let themed = themed_command(command, kind, theme).unwrap();
        let argv = themed.argv;
        assert_eq!(argv, expected);
    }
    themed_command("bat", "highlight", "monokai").err().unwrap();
    themed_command("wrapper bat", "bat", "monokai")
        .err()
        .unwrap();
    for theme in ["../../tmp/theme", "/tmp/theme", "x\n--other", "$(whoami)"] {
        themed_command("highlight", "highlight", theme)
            .err()
            .unwrap();
    }
}

#[test]
fn theme_catalogs_keep_names_and_drop_headers() {
    assert_eq!(
        parse_themes(
            "highlight",
            "Installed themes (located in /themes/):\nacid   : Acid\nbase16/foo : Foo\n"
        )
        .unwrap(),
        ["acid", "base16/foo"]
    );
    assert_eq!(
        parse_themes("pygments", r#"{"styles":{"monokai":{},"friendly":{}}}"#).unwrap(),
        ["friendly", "monokai"]
    );
    assert_eq!(
        parse_themes("bat", "Monokai Extended\nOneHalfDark\n").unwrap(),
        ["Monokai Extended", "OneHalfDark"]
    );
    parse_themes("pygments", "{}").err().unwrap();
}

#[tokio::test]
async fn highlighter_preserves_text_and_removes_its_temporary_input() {
    for (language, extension) in [
        (" .rs/../../escape", "rs"),
        ("../bad", "txt"),
        ("c++", "c++"),
    ] {
        // Emit the input path as well as its contents so cleanup is observable.
        let output = highlight_text(
            HighlightCommand::parse("sh -c 'echo \"$1\"; cat \"$1\"' sh %s").unwrap(),
            language,
            "café\n\u{1b}[31mtext\n",
        )
        .await
        .unwrap();
        let (path, text) = output.split_once('\n').unwrap();
        assert_eq!(Path::new(path).extension().unwrap(), extension);
        assert_eq!(text, "café\n\u{1b}[31mtext\n");
        assert!(!Path::new(path).exists());
    }
}

#[tokio::test]
async fn highlighter_reports_failure_and_cleans_up_input() {
    let error = highlight_text(
        HighlightCommand::parse("sh -c 'echo \"$1\" >&2; exit 7' sh %s").unwrap(),
        "rust",
        "input",
    )
    .await
    .unwrap_err()
    .to_string();
    let path = error
        .strip_prefix("The syntax highlighter failed: ")
        .unwrap();
    assert!(Path::new(path).is_absolute());
    assert!(!Path::new(path).exists());
    assert_eq!(
        highlight_text(HighlightCommand::parse("  ").unwrap(), "rs", "input")
            .await
            .unwrap_err()
            .to_string(),
        "The syntax highlighter is disabled."
    );
}

#[tokio::test]
async fn highlighter_rejects_invalid_output_missing_program_and_timeout() {
    let fixture = crate::test_support::fixture("highlighter");
    let input = fixture.join("input");
    std::fs::write(&input, "text").unwrap();
    for (command, expected) in [
        (
            "sh -c 'printf \"\\377\"'",
            "The syntax highlighter output is not valid UTF-8.",
        ),
        (
            "/nonexistent-slopworld-highlighter",
            "The daemon could not start the syntax highlighter.",
        ),
        ("sh -c 'exec sleep 10'", "The syntax highlighter timed out."),
        (
            "sh -c 'head -c 2097153 /dev/zero'",
            "The syntax highlighter output exceeds the preview limit.",
        ),
    ] {
        assert_eq!(
            run_highlighter_argv(
                &HighlightCommand::parse(command)
                    .unwrap()
                    .with_file(&input)
                    .unwrap()
                    .argv
            )
            .await
            .unwrap_err()
            .to_string(),
            expected
        );
        assert_eq!(std::fs::read_to_string(&input).unwrap(), "text");
    }
}

#[test]
fn highlighter_input_stays_out_of_temporary_projects() {
    // A temporary project named "highlight" lives at temp_dir("highlight") and is
    // mounted read-write into its agents; previews from other projects must not land there.
    let temporary = PathBuf::from(crate::paths::temp_dir("highlight"));
    assert!(!scratch_dir().starts_with(crate::paths::TEMP_ROOT));
    assert!(!scratch_dir().starts_with(&temporary));
    assert!(crate::sandbox::refused(&scratch_dir().to_string_lossy()).is_some());
}

#[test]
fn protecting_highlighter_input_leaves_the_cache_directory_bindable() {
    // Agents share the daemon's uid, so every ancestor of the scratch directory is
    // refused as a bind source; that must not take `~/.cache` away from presets.
    let cache = crate::paths::cache_root();
    for path in [cache.as_path(), cache.parent().unwrap(), &cache.join("pip")] {
        assert_eq!(
            crate::sandbox::refused(&path.to_string_lossy()),
            None,
            "{}",
            path.display()
        );
    }
    let scratch = scratch_dir();
    let above = scratch.parent().unwrap();
    assert!(crate::sandbox::refused(&above.to_string_lossy()).is_some());
}

#[test]
fn highlighter_refuses_a_shared_or_redirected_scratch_directory() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = crate::test_support::fixture("highlight-scratch");
    let elsewhere = fixture.join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o700)).unwrap();
    let linked = fixture.join("linked");
    std::os::unix::fs::symlink(&elsewhere, &linked).unwrap();
    write_scratch(&linked.join("input.txt"), "secret").unwrap_err();
    assert!(!elsewhere.join("input.txt").exists());

    let shared = fixture.join("shared");
    std::fs::create_dir(&shared).unwrap();
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o755)).unwrap();
    write_scratch(&shared.join("input.txt"), "secret").unwrap_err();
    assert!(!shared.join("input.txt").exists());

    let private = fixture.join("private");
    write_scratch(&private.join("input.txt"), "secret").unwrap();
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&private), 0o700);
    assert_eq!(mode(&private.join("input.txt")), 0o600);
    // An existing name, including a planted link, is never reused.
    std::os::unix::fs::symlink(&elsewhere, private.join("link.txt")).unwrap();
    write_scratch(&private.join("link.txt"), "secret").unwrap_err();
    write_scratch(&private.join("input.txt"), "other").unwrap_err();
}

#[tokio::test]
async fn cancelled_highlight_removes_its_temporary_file() {
    let dir = scratch_dir();
    let marker = format!("cancelled-highlight-{}", uuid::Uuid::new_v4());
    let task_marker = marker.clone();
    let mut tasks = tokio::task::JoinSet::new();
    // The highlighter appends its input filename. Let the shell consume that
    // argument instead of passing it to sleep as an invalid duration.
    tasks.spawn(async move {
        highlight_text(
            HighlightCommand::parse("sh -c 'exec sleep 30'").unwrap(),
            "txt",
            &task_marker,
        )
        .await
    });

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
    let mut temporary = None;
    while tokio::time::Instant::now() < deadline {
        // The task creates the private directory on its first highlight.
        let Ok(mut entries) = tokio::fs::read_dir(&dir).await else {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            continue;
        };
        while let Some(entry) = entries.next_entry().await.unwrap() {
            if tokio::fs::read(entry.path()).await.ok().as_deref() == Some(marker.as_bytes()) {
                temporary = Some(entry.path());
                break;
            }
        }
        if temporary.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    tasks.abort_all();
    let cancelled = tasks
        .join_next()
        .await
        .expect("highlight task should finish");
    assert!(matches!(cancelled, Err(error) if error.is_cancelled()));
    let temporary = temporary.expect("highlight input file should be written before cancellation");
    assert!(!temporary.exists());
}

#[test]
fn highlighter_command_appends_or_expands_the_file() {
    let path = Path::new("/tmp/slopworld/highlight/code file.rs");
    assert_eq!(
        HighlightCommand::parse("highlight --out-format=xterm256")
            .unwrap()
            .with_file(path)
            .unwrap()
            .argv,
        [
            "highlight",
            "--out-format=xterm256",
            "/tmp/slopworld/highlight/code file.rs"
        ]
    );
    assert_eq!(
        HighlightCommand::parse("tool --file=%s")
            .unwrap()
            .with_file(path)
            .unwrap()
            .argv,
        ["tool", "--file=/tmp/slopworld/highlight/code file.rs"]
    );
    assert!(
        HighlightCommand::parse("   ")
            .unwrap()
            .with_file(path)
            .is_err()
    );
}

#[test]
fn highlighter_rejects_incomplete_command_quoting() {
    assert!(HighlightCommand::parse("bat 'unfinished").is_err());
    assert!(themed_command("bat 'unfinished", "bat", "").is_err());
}
