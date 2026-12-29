use super::*;

#[test]
fn ages_saturate_and_switch_units_at_the_boundary() {
    let now = 200_000_000;
    for (elapsed, expected) in [
        (0, "0s ago"),
        (59_999, "59s ago"),
        (60_000, "1m ago"),
        (3_599_999, "59m ago"),
        (3_600_000, "1h ago"),
        (86_399_999, "23h ago"),
        (86_400_000, "1d ago"),
    ] {
        assert_eq!(age_at(now - elapsed, now), expected);
    }
    assert_eq!(age_at(now + 1000, now), "0s ago");
}

#[test]
fn relative_times_read_as_ages_in_the_past_and_countdowns_ahead() {
    let now = 200_000_000;
    assert_eq!(relative_at(now - 120_000, now), "2m ago");
    assert_eq!(relative_at(now, now), "0s ago");
    assert_eq!(relative_at(now + 59_999, now), "in 59s");
    assert_eq!(relative_at(now + 3_600_000, now), "in 1h");
    assert_eq!(relative_at(now + 2 * 86_400_000, now), "in 2d");
}

#[test]
fn human_and_json_output_preserve_task_and_status_details() {
    const CHILD: &str = "SLOPCTL_TEST_FORMAT_OUTPUT";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "format::tests::human_and_json_output_preserve_task_and_status_details",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(output.status.success());
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(stdout.contains(concat!(
                "BEGIN OUTPUT\n",
                "t1  alice -> bob  [pending]  2d ago, moved 1h ago\n",
                "  do work\n  next line\n  \n  bob [accepted] at 100\n  bob [working] at 200\n  first\n  bob [working] at 300\n  progress\n  more\n  worker child under alice (durable)\n",
                "?  ? -> ?  [?]  0s ago\n  \n  worker ? under ? (one-shot)\n",
                "?  ? -> ?  [?]  0s ago\n  \nworker   named\n",
                "?  ? -> ?  [?]  0s ago\n  \nworker   fallback\n",
                "?  ? -> ?  [?]  0s ago\n  \nworker   ?\n",
                "{\n  \"ok\": true\n}\n",
                "{\n  \"tasks\": []\n}\n",
                "session   agent\nendpoint  local\ndaemon    unreachable: offline\n",
                "session   ?\nendpoint  ?\ndaemon    unreachable: ?\n",
                "session   agent\nendpoint  local\ndaemon    ok, slopd 1.2.3\npending   2 for you, 3 you sent\n",
                "session   ?\nendpoint  ?\ndaemon    ok, slopd ?\npending   unknown: denied\n",
                "session   ?\nendpoint  ?\ndaemon    ok, slopd ?\npending   unknown: ?\n",
                "END OUTPUT\n"
            )), "{stdout}");
        return;
    }
    // Future timestamps clamp to zero, keeping output deterministic without a clock mock.
    let now = u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap_or(u64::MAX);
    let task = json!({"created_ms": u64::MAX});
    println!("BEGIN OUTPUT");
    emit(
        &json!({"tasks": [
            {"id":"t1", "from":"alice", "to":"bob", "status":"pending", "body":"do work\nnext line\n",
             "created_ms": now - 2 * 86_400_000, "updated_ms":now - 3_600_000, "note":"progress\nmore",
             "history":[{"sender":"bob", "status":"accepted", "timestamp_ms":100},
                        {"sender":"bob", "status":"working", "timestamp_ms":200, "note":"first"},
                        {"sender":"bob", "status":"working", "timestamp_ms":300, "note":"progress\nmore"}],
             "worker":{"session":"child", "parent":"alice", "durable":true}},
            {"created_ms":u64::MAX, "worker":{}}
        ]}),
        false,
    );
    for worker in [
        json!({"name":"named", "session":"ignored"}),
        json!({"session":"fallback"}),
        json!({}),
    ] {
        emit(&json!({"task":task, "worker":worker}), false);
    }
    emit(&json!({"tasks":[]}), false);
    emit(&json!({"ok":true}), false);
    emit(&json!({"tasks":[]}), true);
    for status in [
        json!({"session":"agent", "endpoint":"local", "error":"offline"}),
        json!({}),
        json!({"session":"agent", "endpoint":"local", "daemon":"ok", "version":"1.2.3", "waiting":2, "sent":3}),
        json!({"daemon":"ok", "waiting":2, "error":"denied"}),
        json!({"daemon":"ok"}),
    ] {
        print_status(&status);
    }
    println!("END OUTPUT");
}

#[test]
fn hostile_text_is_escaped_but_line_breaks_stay_where_allowed() {
    let text = "ok\u{1b}[2K\rfake\u{9b}31m\u{202e}txt\n\tnext";
    assert_eq!(
        terminal_safe(text),
        "ok\\u{1b}[2K\\rfake\\u{9b}31m\\u{202e}txt\n\tnext"
    );
    assert_eq!(one_line("a\nb\r"), "a\\nb\\r");
    assert_eq!(terminal_safe("plain é text"), "plain é text");
}

#[test]
fn program_output_loses_its_colors_and_carriage_returns() {
    assert_eq!(
        plain("\u{1b}[1;31merror\u{1b}[0m: no\r\nnext\rover"),
        "error: no\nnext\\rover"
    );
}

#[test]
fn an_unterminated_sequence_hides_no_later_line() {
    for start in ["\u{1b}]0;title", "\u{1b}P", "\u{1b}_"] {
        assert_eq!(plain(&format!("ok {start}\nFAILED\n")), "ok \nFAILED\n");
    }
}

#[test]
fn json_escapes_what_serde_leaves_raw_and_reads_back_the_same() {
    let value = json!({ "text": "a\u{9b}31m\u{7f}\u{202e}\u{1b}é\n" });
    let printed = json_safe(&serde_json::to_string_pretty(&value).unwrap());
    assert!(
        !printed.chars().any(|c| c != '\n' && hostile(c)),
        "{printed}"
    );
    assert_eq!(serde_json::from_str::<Value>(&printed).unwrap(), value);
}
