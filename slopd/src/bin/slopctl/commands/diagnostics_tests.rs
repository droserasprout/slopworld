use super::*;

#[test]
fn sandbox_arguments_escape_controls_without_merging_argument_boundaries() {
    assert_eq!(shell_quote("simple/path"), "simple/path");
    assert_eq!(shell_quote(""), "''");
    assert_eq!(shell_quote("two words"), "'two words'");
    assert_eq!(shell_quote("a'b"), "'a'\\''b'");
    let raw = "mount\nENV=value\r\t\x1b[31m\u{85}";
    let displayed = shell_quote(raw);
    assert_eq!(displayed, "'mount\\nENV=value\\r\\t\\u{1b}[31m\\u{85}'");
    assert!(!displayed.chars().any(char::is_control));
    // Display escaping never mutates the values offered to JSON output.
    let value = json!({"plan": {"mounts": [raw]}});
    assert_eq!(value["plan"]["mounts"][0], raw);
}

#[test]
fn peers_sort_deduplicate_include_host_and_mark_only_the_caller() {
    let peers = json!({"sessions": [
        {"name": "zed"}, {"name": "agent"}, {"name": "host"}, {"name": "agent"}, {}, {"name": 12}
    ]});
    assert_eq!(render_peers(&peers, "agent"), "agent (you)\nhost\nzed\n");
    assert_eq!(render_peers(&json!({}), "host"), "host (you)\n");
    assert_eq!(render_peers(&json!({"sessions": []}), "absent"), "host\n");
}

#[test]
fn peers_request_caller_visible_sessions_in_both_output_modes_and_preserve_refusals() {
    use crate::tests::http_fixture::serve;
    for json in [false, true] {
        let (endpoint, server) = serve("200 OK", r#"{"sessions":[{"name":"agent"}]}"#);
        let result = run_peers(&endpoint, "agent", json);
        let request = server.join().unwrap().unwrap();
        result.unwrap();
        assert!(request.starts_with("GET /api/sessions HTTP/1.1\r\n"));
        assert!(request.to_lowercase().contains("x-slop-session: agent\r\n"));
    }
    let (endpoint, server) = serve("403 Forbidden", r#"{"error":"session denied"}"#);
    let result = run_peers(&endpoint, "agent", false);
    server.join().unwrap().unwrap();
    assert_eq!(result.unwrap_err(), "session denied");
}

#[test]
fn status_requests_health_before_tasks_and_fails_only_when_the_daemon_does_not_answer() {
    use crate::tests::http_fixture::serve_sequence;
    for json in [false, true] {
        for (health_ok, tasks_ok) in [(true, true), (true, false), (false, false)] {
            let responses = if health_ok {
                let mut responses = vec![("200 OK", json!({"version": "1.7"}).to_string())];
                if tasks_ok {
                    // One list per direction: received, then sent.
                    responses.push(("200 OK", json!({"tasks": []}).to_string()));
                    responses.push(("200 OK", json!({"tasks": []}).to_string()));
                } else {
                    responses.push((
                        "403 Forbidden",
                        json!({"error": "tasks denied"}).to_string(),
                    ));
                }
                responses
            } else {
                vec![(
                    "503 Unavailable",
                    json!({"error": "daemon offline"}).to_string(),
                )]
            };
            let (endpoint, server) = serve_sequence(responses);
            let result = run_status(&endpoint, "agent", json, StatusScope::Full);
            let requests = server.join().unwrap().unwrap();
            // A task list failure is a diagnostic; an unanswered health request fails.
            assert_eq!(result.is_ok(), health_ok, "{result:?}");
            assert!(requests.starts_with("GET /api/health HTTP/1.1\r\n"));
            assert_eq!(
                requests.contains("GET /api/tasks?direction=received HTTP/1.1\r\n"),
                health_ok
            );
            assert_eq!(
                requests.contains("GET /api/tasks?direction=sent HTTP/1.1\r\n"),
                tasks_ok
            );
            assert_eq!(
                requests
                    .to_lowercase()
                    .matches("x-slop-session: agent\r\n")
                    .count(),
                1 + usize::from(health_ok) + usize::from(tasks_ok)
            );
        }
    }
}

#[test]
fn status_check_fails_against_a_closed_port() {
    // Bind then drop: the port is closed, as when the daemon's listener is gone.
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let endpoint = Endpoint {
        url: format!("http://127.0.0.1:{port}"),
        token: "secret".into(),
        source: None,
    };
    for json in [false, true] {
        let error = run_status(&endpoint, "host", json, StatusScope::Health).unwrap_err();
        assert_eq!(error, "the daemon did not answer");
    }
}

#[test]
fn sandbox_host_stops_before_launch_and_live_sections() {
    assert_eq!(
        render_sandbox(&json!({"session": "host", "host": true,
        "plan": {"command": ["hidden"]}, "live": {"pane_pid": 99}})),
        "session   host\nsandbox   not applicable (host terminal)\n"
    );
}

#[test]
fn sandbox_without_saved_plan_displays_unknown_live_defaults() {
    for value in [json!({}), json!({"plan": null})] {
        assert_eq!(
            render_sandbox(&value),
            "session   ?\nplan      no saved sandbox launch\nlive      unknown\ncompare   unknown\n"
        );
    }
}

#[test]
fn sandbox_plan_and_processes_keep_argument_boundaries_and_escape_control_text() {
    assert_eq!(
        render_sandbox(&json!({
            "session": "agent", "plan": {"limits": [], "pasta": ["--dns", "two words"],
                "bwrap": [null], "environment": ["A=line\nnext"], "mounts": [], "command": ["a'b", ""]},
            "live": {"status": "running", "pane_pid": 42,
                "processes": [{"pid": 43, "ppid": 42, "argv": ["tool", "two words", false]}, {}]},
            "comparison": "matches"
        })),
        "session   agent\nlimits:\n  (none)\npasta:\n  --dns 'two words'\nbwrap:\n  '<arg>'\nenvironment:\n  'A=line\\nnext'\nmounts:\n  (none)\ncommand:\n  'a'\\''b' ''\nlive      running\npane pid  42\ncompare   matches\nprocess   43 (parent 42)  tool 'two words'  [1 hidden]\nprocess   0 (parent 0)\n"
    );
    assert_eq!(
        render_sandbox(&json!({"session": "agent", "plan": {}})),
        "session   agent\nlimits:\npasta:\nbwrap:\nenvironment:\nmounts:\ncommand:\nlive      unknown\ncompare   unknown\n"
    );
}

#[test]
fn sandbox_groups_options_with_their_values_and_counts_hidden_process_arguments() {
    assert_eq!(
        render_sandbox(&json!({
            "session": "agent",
            "plan": {"mounts": ["--ro-bind", "/usr", "/usr", "--perms", "0700", "--size", "1024",
                "--tmpfs", "/home/u/.ssh", "--unshare-all"]},
            "live": {"status": "live",
                "processes": [{"pid": 7, "ppid": 1, "argv": ["<arg>", "--quiet", "<arg>", "<arg>"]},
                    {"pid": 8, "ppid": 7, "argv": ["<arg>"]}]}
        })),
        "session   agent\nlimits:\npasta:\nbwrap:\nenvironment:\nmounts:\n  --ro-bind /usr /usr\n  --perms 0700 --size 1024 --tmpfs /home/u/.ssh\n  --unshare-all\ncommand:\nlive      live\ncompare   unknown\nprocess   7 (parent 1)  --quiet  [3 hidden]\nprocess   8 (parent 7)  [1 hidden]\n"
    );
}

#[test]
fn sandbox_lists_lapsed_file_binds_after_the_comparison() {
    assert_eq!(
        render_sandbox(&json!({
            "session": "agent", "plan": null, "live": {"status": "live"},
            "comparison": "matches", "lapsed": ["/home/u/.gitconfig"]
        })),
        "session   agent\nplan      no saved sandbox launch\nlive      live\ncompare   matches\nlapsed    /home/u/.gitconfig (replaced on the host; restart the agent to bind it again)\n"
    );
}

#[test]
fn human_sandbox_inspection_fetches_encoded_session_and_propagates_refusal() {
    use crate::tests::http_fixture::serve;
    for success in [false, true] {
        let (endpoint, server) = if success {
            serve("200 OK", r#"{"session":"host","host":true}"#)
        } else {
            serve("403 Forbidden", r#"{"error":"inspection denied"}"#)
        };
        let result = run_sandbox_inspect(&endpoint, "host", false, "a/b?c");
        let request = server.join().unwrap().unwrap();
        assert!(request.starts_with("GET /api/sessions/a%2Fb%3Fc/sandbox HTTP/1.1\r\n"));
        if success {
            result.unwrap();
        } else {
            assert_eq!(result.unwrap_err(), "inspection denied");
        }
    }
}

#[test]
fn sandbox_plan_shows_launcher_and_descriptor_only_when_present() {
    assert_eq!(
        render_sandbox(&json!({"session": "agent", "plan": {
            "pasta": ["pasta"], "launcher": ["slopd", "launch"], "bwrap": ["bwrap"],
            "descriptor": ["--setenv", "TOKEN"], "command": ["agent"]}})),
        "session   agent\nlimits:\npasta:\n  pasta\nlauncher:\n  slopd launch\nbwrap:\n  bwrap\ndescriptor:\n  --setenv TOKEN\nenvironment:\nmounts:\ncommand:\n  agent\nlive      unknown\ncompare   unknown\n"
    );
}
