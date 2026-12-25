use super::*;
use serde_json::json;

fn current_file() -> CurrentFile {
    CurrentFile {
        path: String::new(),
        included: true,
    }
}

/// A match record over the record limit, as ripgrep writes for a minified line.
/// Field order as ripgrep writes it, not sorted as `json!` would.
fn long_match_record(line: u64) -> String {
    format!(
        r#"{{"type":"match","data":{{"path":{{"text":"long.js"}},"lines":{{"text":"needle{}"}},"line_number":{line},"absolute_offset":0,"submatches":[{{"match":{{"text":"needle"}},"start":0,"end":6}}]}}}}"#,
        "x".repeat(SEARCH_RECORD_LIMIT)
    )
}

fn match_record() -> String {
    json!({"type": "match", "data": {
        "path": {"text": "keep.txt"}, "lines": {"text": "needle"},
        "line_number": 1, "submatches": [{"start": 0}]
    }})
    .to_string()
}

#[tokio::test]
async fn excluded_oversized_matches_do_not_truncate_selected_files() {
    let fixture = crate::test_support::fixture("search-excluded-oversized");
    std::fs::write(
        fixture.join("skip.txt"),
        format!("needle{}\n", "x".repeat(SEARCH_RECORD_LIMIT)),
    )
    .unwrap();
    std::fs::write(fixture.join("keep.txt"), "needle\n").unwrap();
    let result = search(
        &fixture,
        &SearchOptions {
            q: "needle".into(),
            include: "keep.txt".into(),
            limit: Some(1),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(result.matches.len(), 1);
    assert_eq!(result.matches[0].path, "keep.txt");
    assert!(!result.truncated);
}

#[tokio::test]
async fn early_scan_exits_stop_and_reap_the_child() {
    let matched = match_record();
    for (output, piped, truncated) in [
        ("invalid json".to_string(), true, None),
        (String::new(), false, None),
        (
            format!("{}\n{matched}", long_match_record(1)),
            true,
            Some(true),
        ),
        (format!("{matched}\n{matched}"), true, Some(true)),
    ] {
        // Emit the requested records, then stay alive with stdout open. Cleanup must
        // finish without waiting for EOF or the sleeping process's normal exit.
        let mut child = tokio::process::Command::new("sh")
            .args([
                "-c",
                "printf '%s\n' \"$1\"; exec sleep 300",
                "search-fixture",
                &output,
            ])
            .stdout(if piped {
                std::process::Stdio::piped()
            } else {
                std::process::Stdio::null()
            })
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(20),
            collect_search_output(&mut child, None, 1, std::time::Duration::from_secs(120)),
        )
        .await
        .expect("early scan exit must stop the child promptly");
        if let Some(truncated) = truncated {
            assert_eq!(result.unwrap().truncated, truncated);
        } else {
            let error = result.unwrap_err();
            if piped {
                assert!(error.is::<serde_json::Error>());
            } else {
                assert!(error.is::<MissingOutput>());
            }
        }
        assert!(child.try_wait().unwrap().is_some());
        assert!(child.id().is_none(), "child must already be reaped");
    }
}

#[tokio::test]
async fn fully_drained_scan_checks_exit_status_without_false_truncation() {
    for status in [0, 1, 2] {
        let mut child = tokio::process::Command::new("sh")
            .args([
                "-c",
                "printf '%s\n' \"$1\"; exit \"$2\"",
                "search-fixture",
                &match_record(),
                &status.to_string(),
            ])
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let result =
            collect_search_output(&mut child, None, 1, std::time::Duration::from_secs(120)).await;
        if status == 2 {
            assert!(result.unwrap_err().to_string().contains("Ripgrep exited"));
        } else {
            let result = result.unwrap();
            assert_eq!(result.matches.len(), 1);
            assert!(!result.truncated);
        }
        assert!(child.id().is_none());
    }
}

#[tokio::test]
async fn an_unreadable_folder_does_not_discard_other_matches() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = crate::test_support::fixture("search-unreadable");
    std::fs::write(fixture.join("keep.txt"), "needle\n").unwrap();
    let locked = fixture.join("locked");
    std::fs::create_dir(&locked).unwrap();
    let permit = |mode| {
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    permit(0o000);
    let query = |q: &str| SearchOptions {
        q: q.into(),
        regex: true,
        ..Default::default()
    };
    let found = search(&fixture, &query("needle")).await;
    let none = search(&fixture, &query("absent")).await;
    let invalid = search(&fixture, &query("(")).await;
    permit(0o755);

    let found = found.unwrap();
    assert_eq!(found.matches.len(), 1);
    assert!(!found.truncated);
    assert!(none.unwrap().matches.is_empty());
    invalid.unwrap_err();
}

#[tokio::test]
async fn a_scan_past_its_time_limit_stops_and_keeps_what_it_found() {
    // One match, then a scan that never ends with stdout still open.
    let mut child = tokio::process::Command::new("sh")
        .args([
            "-c",
            "printf '%s\n' \"$1\"; exec sleep 300",
            "search-fixture",
            &match_record(),
        ])
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        // Long enough for the shell to print its match on a busy machine.
        collect_search_output(&mut child, None, 10, std::time::Duration::from_secs(3)),
    )
    .await
    .expect("the time limit must stop the scan")
    .unwrap();
    assert_eq!(result.matches.len(), 1);
    assert_eq!(result.matches[0].path, "keep.txt");
    assert!(result.truncated);
    assert!(child.id().is_none(), "child must already be reaped");
}

#[test]
fn ripgrep_runs_on_two_threads() {
    let command = build_rg_command(std::path::Path::new("."), &SearchOptions::default());
    assert!(command.as_std().get_args().any(|arg| arg == "--threads=2"));
}

#[tokio::test]
async fn daemon_ripgrep_config_cannot_hide_requested_matches() {
    let fixture = crate::test_support::fixture("search-rg-config");
    std::fs::write(fixture.join("keep.txt"), "needle\n").unwrap();
    let config = fixture.join("rg.conf");
    std::fs::write(&config, "--glob=!*.txt\n").unwrap();
    let request = SearchOptions {
        q: "needle".into(),
        limit: Some(100),
        ..Default::default()
    };
    // Set the child's environment only; parallel tests must not share process-global changes.
    let output = build_rg_command(&fixture, &request)
        .env("RIPGREP_CONFIG_PATH", &config)
        .output()
        .await
        .unwrap();
    assert!(output.status.success());
    let mut included = current_file();
    let matches: Vec<_> = output
        .stdout
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .filter_map(
            |line| match decode_event(line, None, &mut included).unwrap() {
                Decoded::Match(matched) => Some(matched),
                _ => None,
            },
        )
        .collect();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].path, "keep.txt");
    assert_eq!(matches[0].text, "needle");
}

#[tokio::test]
async fn search_record_reader_stops_at_its_byte_limit() {
    let mut exact = tokio::io::BufReader::new(&b"1234\n"[..]);
    assert!(matches!(
        super::read_search_record(&mut exact, 5).await.unwrap(),
        Some(super::SearchRecord::Line(record)) if record.as_slice() == b"1234\n"
    ));

    let mut oversized = tokio::io::BufReader::new(&b"12345\n"[..]);
    assert!(matches!(
        super::read_search_record(&mut oversized, 5).await.unwrap(),
        // The overflowing chunk is left unread, so nothing of this record was kept.
        Some(super::SearchRecord::TooLarge(prefix)) if prefix.is_empty()
    ));

    let mut unterminated = tokio::io::BufReader::new(&b"12345"[..]);
    assert!(matches!(
        super::read_search_record(&mut unterminated, 4)
            .await
            .unwrap(),
        Some(super::SearchRecord::TooLarge(_))
    ));
}

#[test]
fn malformed_search_events_fail_instead_of_fabricating_matches() {
    let mut included = current_file();
    for record in [
        json!({"type": "match", "data": {}}),
        json!({"type": "begin", "data": {"path": {"bytes": "invalid!"}}}),
        json!({"type": "match", "data": {
            "path": {"text": "./ok.txt"}, "lines": {"text": "needle"},
            "line_number": 1, "submatches": []
        }}),
    ] {
        decode_event(&serde_json::to_vec(&record).unwrap(), None, &mut included).unwrap_err();
    }
    let end = br#"{"type":"end","data":{"path":{"text":"./ok.txt"}}}"#;
    assert!(matches!(
        decode_event(end, None, &mut included).unwrap(),
        Decoded::Other
    ));
}

#[test]
fn search_preview_caps_a_long_line_around_its_match() {
    let text = format!("{}test{}", "x".repeat(2_000), "y".repeat(2_000));
    let preview = search_preview(&text, 2_001);

    assert!(preview.contains("test"));
    assert!(preview.starts_with('…'));
    assert!(preview.ends_with('…'));
    assert!(preview.len() <= SEARCH_TEXT_LIMIT + 6);
}

#[test]
fn search_preview_preserves_utf8_boundaries() {
    let text = format!("{}test{}", "é".repeat(800), "é".repeat(800));
    let preview = search_preview(&text, 1_601);

    assert!(preview.contains("test"));
    std::str::from_utf8(preview.as_bytes()).unwrap();
}

#[tokio::test]
async fn one_long_matching_line_does_not_end_the_search() {
    let fixture = crate::test_support::fixture("search-long-line");
    std::fs::write(
        fixture.join("a.min.js"),
        format!(
            "first\n{} needle {}\n",
            "x".repeat(100_000),
            "y".repeat(100)
        ),
    )
    .unwrap();
    for i in 1..=30 {
        std::fs::write(fixture.join(format!("f{i}.txt")), format!("needle {i}\n")).unwrap();
    }
    let result = search(
        &fixture,
        &SearchOptions {
            q: "needle".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(!result.truncated);
    assert_eq!(result.matches.len(), 31);
    let long = result
        .matches
        .iter()
        .find(|row| row.path == "a.min.js")
        .expect("the long line is listed");
    assert_eq!((long.line, long.text.as_str()), (2, LONG_LINE_TEXT));
}

#[test]
fn line_number_scan_finds_the_field_across_chunks_and_ignores_quoted_text() {
    let record = br#"{"type":"match","data":{"path":{"text":"\"line_number\":9"},"lines":{"text":"x\"line_number\":7"},"line_number":12345,"absolute_offset":0}}"#;
    for split in 0..record.len() {
        let mut scan = LineNumberScan::default();
        for chunk in record[..split].chunks(3).chain([&record[split..]]) {
            scan.feed(chunk);
        }
        assert_eq!(scan.found, Some(12345), "split at {split}");
    }
}

#[tokio::test]
async fn git_metadata_of_nested_repositories_is_not_searched() {
    let fixture = crate::test_support::fixture("search-nested-git");
    let write = |path: &str| {
        let path = fixture.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "needle\n").unwrap();
    };
    write("a.txt");
    write(".git/x");
    write("vendor/lib/.git/config");
    // A submodule or linked worktree has a `.git` file instead.
    write("vendor/linked/.git");
    let found = search(
        &fixture,
        &SearchOptions {
            q: "needle".into(),
            hidden: true,
            gitignore: false,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let paths: Vec<_> = found.matches.iter().map(|m| m.path.as_str()).collect();
    assert_eq!(paths, ["a.txt"]);
}
