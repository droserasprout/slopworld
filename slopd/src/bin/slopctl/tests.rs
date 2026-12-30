use crate::cli::{Command, parse_command, parse_command_with_task_id};
use crate::commands::{
    InboxFilter, RemoteCommand, SpawnArgs, TaskRef, UpdateAction, run_agent_create, run_spawn,
    task_is_terminal, wait_for_task, wait_state,
};
use crate::http::{Endpoint, request};
use crate::logs::{
    DEFAULT_LOG_LINES, LogsOptions, clean_log_line, parse_logs_args, source_command, write_log_line,
};
use crate::shared::application_paths;
use serde_json::{Value, json};
use std::time::Duration;

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

#[path = "http_fixture.rs"]
pub(crate) mod http_fixture;
use http_fixture::{serve, serve_raw};

#[test]
fn agent_actions_and_project_queries_use_the_named_routes() {
    for (command, method, path, reply) in [
        (
            "agent start a+b",
            "POST",
            "/api/sessions/a%2Bb/start",
            r#"{"ok":true}"#,
        ),
        (
            "agent resume a+b",
            "POST",
            "/api/sessions/a%2Bb/resume",
            r#"{"ok":true}"#,
        ),
        (
            "agent restart a+b",
            "POST",
            "/api/sessions/a%2Bb/restart",
            r#"{"ok":true}"#,
        ),
        (
            "agent stop a+b",
            "POST",
            "/api/sessions/a%2Bb/stop",
            r#"{"ok":true}"#,
        ),
        (
            "agent remove a+b",
            "DELETE",
            "/api/sessions/a%2Bb",
            r#"{"ok":true}"#,
        ),
        (
            "project list",
            "GET",
            "/api/projects",
            r#"{"projects":[{"name":"a+b"}]}"#,
        ),
        (
            "project show a+b",
            "GET",
            "/api/projects/a%2Bb",
            r#"{"name":"a+b"}"#,
        ),
    ] {
        let (endpoint, server) = serve("200 OK", reply);
        let Command::Remote(command) = parse_command(&words(command)).unwrap() else {
            panic!("expected a remote command");
        };
        command.run(&endpoint, "host", false).unwrap();
        assert!(
            server
                .join()
                .unwrap()
                .unwrap()
                .starts_with(&format!("{method} {path} HTTP/"))
        );
    }
}

#[test]
fn command_parser_builds_delegation_and_update_commands() {
    assert_eq!(
        parse_command(&words("task delegate agent fix the pane")),
        Ok(Command::Remote(RemoteCommand::Delegate {
            card: None,
            to: "agent".to_string(),
            body: "fix the pane".to_string(),
            result: Vec::new(),
        }))
    );
    assert_eq!(
        parse_command(&words("task finish --id task-7 shipped safely")),
        Ok(Command::Remote(RemoteCommand::Update {
            action: UpdateAction::Finish,
            id: "task-7".into(),
            note: Some("shipped safely".to_string()),
            skip_checks: None,
            fields: Vec::new(),
        }))
    );
    assert_eq!(
        parse_command(&words("task wait task-7")),
        Ok(Command::Remote(RemoteCommand::Wait {
            id: "task-7".to_string(),
        }))
    );
    assert_eq!(
        parse_command(&words(
            "worker spawn --project repo --template codex inspect the build"
        )),
        Ok(Command::Remote(RemoteCommand::Spawn(SpawnArgs {
            card: None,
            name: Default::default(),
            worktree: Default::default(),
            project: "repo".to_string(),
            template: "codex".to_string(),
            durable: true,
            body: "inspect the build".to_string(),
            result: Vec::new(),
        })))
    );
    assert_eq!(
        parse_command(&words(
            "worker spawn --project repo --template codex run the checks"
        )),
        Ok(Command::Remote(RemoteCommand::Spawn(SpawnArgs {
            card: None,
            name: Default::default(),
            worktree: Default::default(),
            project: "repo".to_string(),
            template: "codex".to_string(),
            durable: true,
            body: "run the checks".to_string(),
            result: Vec::new(),
        })))
    );
    assert_eq!(
        parse_command(&words("sandbox inspect agent")),
        Ok(Command::Remote(RemoteCommand::SandboxInspect {
            name: "agent".into(),
        }))
    );
    assert_eq!(
        parse_command(&words(
            "agent create worker --project repo --template team-review --start"
        )),
        Ok(Command::Remote(RemoteCommand::AgentCreate {
            name: "worker".into(),
            project: "repo".into(),
            template: "team-review".into(),
            start: true,
        }))
    );
    assert_eq!(
        parse_command(&words("template show team-review")),
        Ok(Command::Remote(RemoteCommand::TemplateShow {
            name: "team-review".into(),
            project: None,
        }))
    );
    assert_eq!(
        parse_command(&words("template show team-review --project repo")),
        Ok(Command::Remote(RemoteCommand::TemplateShow {
            name: "team-review".into(),
            project: Some("repo".into()),
        }))
    );
    assert_eq!(
        parse_command(&words("template list")),
        Ok(Command::Remote(RemoteCommand::Templates { project: None }))
    );
    assert_eq!(
        parse_command(&words("template list --project repo")),
        Ok(Command::Remote(RemoteCommand::Templates {
            project: Some("repo".into())
        }))
    );
}

#[test]
fn compatibility_command_aliases_are_rejected() {
    for command in [
        "delegate agent fix the pane",
        "spawn --project repo --template codex inspect the build",
        "wait task-7",
        "accept task-7 accepted",
        "progress task-7 working",
        "finish task-7 done",
        "fail task-7 failed",
        "rm task-7",
        "prune --all",
        "inbox --all",
        "templates",
    ] {
        assert!(
            parse_command(&words(command)).is_err(),
            "accepted alias: {command}"
        );
    }
    parse_command(&words("worker --project repo --template codex task")).unwrap_err();
    parse_command(&words("task task-7")).unwrap_err();
}

#[test]
fn task_commands_require_explicit_subcommands() {
    assert_eq!(
        parse_command(&words("task wait")).unwrap_err(),
        "task wait needs the task ID returned by task delegate or worker spawn; it does not default to SLOPWORLD_TASK_ID"
    );
    assert_eq!(
        parse_command(&words("task show task-7")),
        Ok(Command::Remote(RemoteCommand::Task {
            id: "task-7".into()
        }))
    );
    parse_command(&words("task task-7")).unwrap_err();
}

#[test]
fn task_commands_resolve_the_current_task_when_id_is_omitted() {
    let task_id = Some("task-7");
    let current = || TaskRef::Current {
        launch: Some("task-7".into()),
    };
    assert_eq!(
        parse_command_with_task_id(&words("task show"), task_id),
        Ok(Command::Remote(RemoteCommand::Task { id: current() }))
    );
    // Without a launch task the daemon's open tasks still decide.
    assert_eq!(
        parse_command_with_task_id(&words("task finish"), None),
        Ok(Command::Remote(RemoteCommand::Update {
            action: UpdateAction::Finish,
            id: TaskRef::Current { launch: None },
            note: None,
            skip_checks: None,
            fields: Vec::new(),
        }))
    );
    for command in ["task wait", "task cancel"] {
        let error = parse_command_with_task_id(&words(command), task_id).unwrap_err();
        assert!(
            error.contains("does not default to SLOPWORLD_TASK_ID"),
            "{error}"
        );
    }
    assert_eq!(
        parse_command_with_task_id(&words("task wait task-9"), task_id),
        Ok(Command::Remote(RemoteCommand::Wait {
            id: "task-9".into()
        }))
    );
    for (command, action) in [
        ("task accept", UpdateAction::Accept),
        ("task progress", UpdateAction::Progress),
        ("task finish", UpdateAction::Finish),
        ("task fail", UpdateAction::Fail),
    ] {
        assert_eq!(
            parse_command_with_task_id(&words(command), task_id),
            Ok(Command::Remote(RemoteCommand::Update {
                action,
                id: current(),
                note: None,
                skip_checks: None,
                fields: Vec::new(),
            }))
        );
    }
    // A worker's bare remove would delete the result its sender has yet to read.
    assert!(
        parse_command_with_task_id(&words("task remove"), task_id)
            .unwrap_err()
            .contains("does not default to SLOPWORLD_TASK_ID")
    );
    assert_eq!(
        parse_command_with_task_id(&words("task show other-task"), task_id),
        Ok(Command::Remote(RemoteCommand::Task {
            id: "other-task".into()
        }))
    );
}

#[test]
fn command_tree_has_group_and_leaf_help() {
    for command in [
        "task",
        "task list",
        "task show",
        "worker",
        "worker spawn",
        "template",
        "template list",
        "template show",
        "agent create",
        "sandbox inspect",
        "worktree",
        "paths",
    ] {
        let Command::Help { usage } = parse_command(&words(&format!("{command} --help"))).unwrap()
        else {
            panic!("missing help: {command}")
        };
        let usage = usage.to_string();
        assert!(usage.contains("Usage:"), "{command}: {usage}");
        assert!(
            usage.contains(&format!("slopctl {command}")),
            "{command}: {usage}"
        );
    }
}

#[test]
fn task_text_preserves_help_words_and_flags() {
    for text in ["help", "please help me", "--help", "-h"] {
        let mut args = words("task delegate agent --");
        args.extend(words(text));
        assert_eq!(
            parse_command(&args),
            Ok(Command::Remote(RemoteCommand::Delegate {
                card: None,
                to: "agent".into(),
                body: text.into(),
                result: Vec::new(),
            }))
        );
        for (command, action) in [
            ("accept", UpdateAction::Accept),
            ("progress", UpdateAction::Progress),
            ("finish", UpdateAction::Finish),
            ("fail", UpdateAction::Fail),
        ] {
            let mut args = words(&format!("task {command} --id task-7 --"));
            args.extend(words(text));
            assert_eq!(
                parse_command(&args),
                Ok(Command::Remote(RemoteCommand::Update {
                    action,
                    id: "task-7".into(),
                    note: Some(text.into()),
                    skip_checks: None,
                    fields: Vec::new(),
                }))
            );
        }
    }
}

#[test]
fn spawn_preserves_task_text_after_template_options() {
    for durable in [false, true] {
        for text in ["- investigate the failure", "help", "--help", "-h"] {
            // Check both a quoted body and a body spread over several arguments.
            for body_args in [vec![text.to_string()], words(text)] {
                let mut args = words("worker spawn");
                if !durable {
                    args.push("--one-shot".into());
                }
                args.push("--project".into());
                args.push("repo".into());
                args.push("--template".into());
                args.push("codex".into());
                args.push("--".into());
                args.extend(body_args);
                assert_eq!(
                    parse_command(&args),
                    Ok(Command::Remote(RemoteCommand::Spawn(SpawnArgs {
                        card: None,
                        name: Default::default(),
                        worktree: Default::default(),
                        project: "repo".into(),
                        template: "codex".into(),
                        durable,
                        body: text.into(),
                        result: Vec::new(),
                    })))
                );
            }
        }
    }
}

#[test]
fn spawn_delimiter_preserves_options_as_literal_task_text() {
    for durable in [false, true] {
        for json in [false, true] {
            for body in [
                "--durable",
                "--template other --project elsewhere",
                "--json",
                "--",
            ] {
                let args = words(&format!(
                    "worker spawn --project repo --template review {} {} -- {body}",
                    if durable { "" } else { "--one-shot" },
                    if json { "--json" } else { "" },
                ));
                let parsed = crate::cli::parse(args, None).unwrap();
                assert_eq!(parsed.json, json);
                assert_eq!(
                    parsed.command,
                    Command::Remote(RemoteCommand::Spawn(SpawnArgs {
                        card: None,
                        name: Default::default(),
                        worktree: Default::default(),
                        project: "repo".into(),
                        template: "review".into(),
                        durable,
                        body: body.into(),
                        result: Vec::new(),
                    }))
                );
            }
        }
    }
    parse_command(&words("worker spawn --project repo --template review --")).unwrap_err();
}

#[test]
fn every_command_has_nested_help() {
    for command in [
        "worker", "template", "agent", "task", "peers", "status", "sandbox", "logs", "config",
        "worktree", "paths",
    ] {
        for flag in ["-h", "--help"] {
            assert!(
                matches!(
                    parse_command(&words(&format!("{command} {flag}"))),
                    Ok(Command::Help { .. })
                ),
                "{command} {flag}"
            );
        }
    }
}

#[test]
fn help_subcommands_resolve_the_full_target_path() {
    for (input, target) in [
        ("help task", "task"),
        ("help task wait", "task wait"),
        ("task help wait", "task wait"),
        ("help worker spawn", "worker spawn"),
        ("task help finish", "task finish"),
        ("help config set", "config set"),
    ] {
        let Command::Help { usage } = parse_command(&words(input)).unwrap() else {
            panic!("missing help: {input}")
        };
        let usage = usage.to_string();
        assert!(
            usage.contains(&format!("Usage: slopctl {target} ")),
            "{input}: {usage}"
        );
    }
    for input in ["help unknown", "help task unknown", "task help unknown"] {
        assert!(parse_command(&words(input)).is_err(), "{input}");
    }
}

#[test]
fn spawn_posts_template_and_task_body_to_worker_endpoint() {
    let (endpoint, server) = serve(
        "200 OK",
        r#"{"task":{"id":"task-7"},"worker":{"name":"child"}}"#,
    );
    run_spawn(
        &endpoint,
        "host",
        true,
        &SpawnArgs {
            card: None,
            name: "build-review".into(),
            worktree: "review-checkout".into(),
            project: "repo".into(),
            template: "codex".into(),
            durable: true,
            body: "inspect the build".into(),
            result: Vec::new(),
        },
    )
    .unwrap();
    let request = server.join().unwrap().unwrap();
    assert!(request.starts_with("POST /api/workers HTTP/1.1\r\n"));
    let body = request.split("\r\n\r\n").nth(1).unwrap();
    let body: Value = serde_json::from_str(body).unwrap();
    assert_eq!(body["name"], "build-review");
    assert_eq!(body["project"], "repo");
    assert_eq!(body["template"], "codex");
    assert_eq!(body["durable"], true);
    assert_eq!(body["body"], "inspect the build");
    assert_eq!(body["worktree"], "review-checkout");
    for field in ["new_worktree", "base", "worktree_name"] {
        assert!(
            body.get(field).is_none(),
            "unexpected allocation field: {field}"
        );
    }
}

#[test]
fn agent_create_posts_template_project_and_start_to_catalog_endpoint() {
    let (endpoint, server) = serve("200 OK", r#"{"ok":true,"session":"worker"}"#);
    run_agent_create(
        &endpoint,
        "host",
        true,
        "worker",
        "repo",
        "team-review",
        true,
    )
    .unwrap();
    let request = server.join().unwrap().unwrap();
    assert!(request.starts_with("POST /api/templates/team-review/create HTTP/1.1\r\n"));
    let body = request.split("\r\n\r\n").nth(1).unwrap();
    let body: Value = serde_json::from_str(body).unwrap();
    assert_eq!(body["name"], "worker");
    assert_eq!(body["project"], "repo");
    assert_eq!(body["start"], true);
}

#[test]
fn task_prune_flag_names_the_participant_widening_the_daemon_applies() {
    // `?all=true` widens prune to every participant's terminal tasks; it never
    // selects unfinished tasks, so the flag must not promise that.
    assert_eq!(
        parse_command(&words("task prune --all-participants")),
        Ok(Command::Remote(RemoteCommand::Prune { all: true }))
    );
    assert_eq!(
        parse_command(&words("task prune")),
        Ok(Command::Remote(RemoteCommand::Prune { all: false }))
    );
    parse_command(&words("task prune --include-active")).unwrap_err();
}

#[test]
fn command_parser_validates_fixed_arity_and_flags() {
    assert!(
        parse_command(&words("peers now"))
            .unwrap_err()
            .contains("unexpected argument")
    );
    parse_command(&words("task")).unwrap_err();
    parse_command(&words("task prune --wat")).unwrap_err();
    parse_command(&words("task list --status")).unwrap_err();
    parse_command(&words("worker spawn parent task")).unwrap_err();
    parse_command(&words("template list --wat")).unwrap_err();
    parse_command(&words("task wait")).unwrap_err();
    parse_command(&words("task wait task-7 extra")).unwrap_err();
}

#[test]
fn global_json_flag_is_parsed_with_command_options() {
    let parsed = crate::cli::parse(words("task list --all --json"), None).unwrap();
    assert!(parsed.json);
    assert_eq!(
        parsed.command,
        Command::Remote(RemoteCommand::Inbox {
            filter: InboxFilter {
                all: true,
                sent: false,
                received: false,
                status: None,
            },
        })
    );
}

#[test]
fn logs_default_to_a_bounded_tail() {
    assert_eq!(
        parse_logs_args(&[]).unwrap(),
        LogsOptions {
            mode: crate::shared::application_paths::Mode::Native,
            lines: DEFAULT_LOG_LINES,
            follow: false,
        }
    );
}

#[test]
fn logs_accept_follow_and_a_line_count() {
    assert_eq!(
        parse_logs_args(&words("-f --lines=37")).unwrap(),
        LogsOptions {
            mode: crate::shared::application_paths::Mode::Native,
            lines: 37,
            follow: true,
        }
    );
}

#[test]
fn logs_reject_a_source_and_invalid_line_counts() {
    parse_logs_args(&words("game")).unwrap_err();
    parse_logs_args(&words("--lines 0")).unwrap_err();
    parse_logs_args(&words("--lines 100001")).unwrap_err();
}

#[test]
fn inbox_asks_the_daemon_for_direction_and_filters_status_newest_first() {
    // The daemon answers direction by identity; labels here may predate a rename.
    let inbox = json!({
        "tasks": [
            { "id": "sent", "from": "old-me", "to": "agent", "status": "working", "created_ms": 1 },
            { "id": "done", "from": "old-me", "to": "agent", "status": "done", "created_ms": 2 },
            { "id": "received", "from": "agent", "to": "old-me", "status": "queued", "created_ms": 3 }
        ]
    });
    let ids = |filter: InboxFilter| {
        filter
            .apply(&inbox)
            .into_iter()
            .map(|task| task["id"].as_str().unwrap())
            .collect::<Vec<_>>()
    };
    let path = |args: &str| parse_inbox(&words(args)).unwrap().path();

    assert_eq!(ids(InboxFilter::default()), ["received", "sent"]);
    assert_eq!(path(""), "/api/tasks");
    assert_eq!(path("--sent"), "/api/tasks?direction=sent");
    assert_eq!(path("--received"), "/api/tasks?direction=received");
    assert_eq!(path("--sent --received"), "/api/tasks");
    assert_eq!(
        ids(parse_inbox(&words("--all --sent --received")).unwrap()),
        ["received", "done", "sent"]
    );
    assert_eq!(ids(parse_inbox(&words("--status done")).unwrap()), ["done"]);
    parse_inbox(&words("--unknown")).unwrap_err();
    parse_inbox(&words("--status complete")).unwrap_err();
}

#[test]
fn task_completion_treats_only_known_terminal_states_as_final() {
    for status in ["queued", "accepted", "working"] {
        assert!(
            !task_is_terminal(&json!({
                "task": { "status": status }
            }))
            .unwrap()
        );
    }
    for status in ["done", "failed", "canceled"] {
        assert!(
            task_is_terminal(&json!({
                "task": { "status": status }
            }))
            .unwrap()
        );
    }
    assert!(!task_is_terminal(&json!({ "task": { "status": "stalled" } })).unwrap());
    assert_eq!(
        task_is_terminal(&json!({})).unwrap_err(),
        "response is missing task"
    );
}

#[test]
fn wait_state_names_the_dialog_holding_the_recipient() {
    assert_eq!(
        wait_state(
            &json!({ "task": { "status": "working", "recipient_held": "a permission prompt" } }),
            "working"
        ),
        "working, held: a permission prompt; ask the user to answer it in that terminal"
    );
    assert_eq!(
        wait_state(&json!({ "task": { "status": "working" } }), "working"),
        "working"
    );
}

#[test]
fn wait_returns_an_already_completed_task() {
    let (endpoint, server) = serve("200 OK", r#"{"task":{"id":"task-7","status":"done"}}"#);
    let task = wait_for_task(&endpoint, "caller", "task-7", Duration::ZERO).unwrap();
    assert_eq!(task["task"]["id"], "task-7");
    assert_eq!(task["task"]["status"], "done");
    let request = server.join().unwrap().unwrap();
    assert!(request.starts_with("GET /api/tasks/task-7 HTTP/1.1\r\n"));
}

#[test]
fn peer_names_are_sorted_unique_and_always_include_the_host() {
    let sessions = json!({
        "sessions": [
            { "name": "zeta" },
            { "name": "host" },
            { "name": "alpha" },
            { "name": "alpha" },
            { "not_name": "ignored" }
        ]
    });
    assert_eq!(
        crate::commands::peer_names(&sessions),
        ["alpha", "host", "zeta"]
    );
    assert_eq!(crate::commands::peer_names(&json!({})), ["host"]);
}

#[test]
fn log_lines_are_cleaned_and_rendered_in_all_output_modes() {
    assert_eq!(clean_log_line("line\r\n".into()), "line");
    assert_eq!(clean_log_line("line\n".into()), "line");
    assert_eq!(clean_log_line("line".into()), "line");

    let mut output = Vec::new();
    write_log_line(&mut output, "plain", false).unwrap();
    write_log_line(&mut output, "structured", true).unwrap();
    let output = String::from_utf8(output).unwrap();
    let lines = output.lines().collect::<Vec<_>>();

    assert_eq!(lines[0], "plain");
    assert_eq!(
        serde_json::from_str::<Value>(lines[1]).unwrap(),
        json!({ "source": "daemon", "line": "structured" })
    );
}

#[test]
fn native_logs_read_the_user_journal() {
    let options = LogsOptions {
        mode: crate::shared::application_paths::Mode::Native,
        lines: 17,
        follow: true,
    };
    let daemon = source_command(options);
    let daemon_args = daemon
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert_eq!(daemon.get_program(), "journalctl");
    assert!(daemon_args.windows(2).any(|args| args == ["--lines", "17"]));
    assert!(daemon_args.iter().any(|arg| arg == "--follow"));
}

#[test]
fn request_sends_headers_and_supports_each_used_method() {
    for (method, body) in [
        ("GET", None),
        ("DELETE", None),
        ("POST", Some(json!({ "to": "host", "body": "check" }))),
    ] {
        let path = if method == "GET" {
            "/api/health"
        } else if method == "POST" {
            "/api/tasks"
        } else {
            "/api/sessions/test"
        };
        let (endpoint, server) = serve(
            "200 OK",
            if method == "POST" {
                r#"{"task":{"id":"check"}}"#
            } else {
                r#"{"ok":true}"#
            },
        );
        let value = request(&endpoint, "caller", method, path, body).unwrap();
        if method == "POST" {
            assert_eq!(value["task"]["id"], "check");
        } else {
            assert_eq!(value["ok"], true);
        }
        let received = server.join().unwrap().unwrap();
        assert!(received.starts_with(&format!("{method} {path} HTTP/1.1\r\n")));
        let lower = received.to_ascii_lowercase();
        assert!(lower.contains("x-slop-token: secret\r\n"));
        assert!(lower.contains("x-slop-session: caller\r\n"));
        if method == "POST" {
            let (_, body) = received.split_once("\r\n\r\n").unwrap();
            // The wire form lists the request's repeated fields, empty or not.
            assert_eq!(
                serde_json::from_str::<Value>(body).unwrap(),
                json!({ "to": "host", "body": "check", "result": [] })
            );
        }
    }
    assert_eq!(
        request(
            &Endpoint {
                url: String::new(),
                token: String::new(),
                source: None,
            },
            "caller",
            "PUT",
            "/unused",
            None,
        )
        .unwrap_err(),
        "unsupported request: PUT"
    );
}

#[test]
fn request_preserves_protobuf_refusal_details() {
    let (endpoint, server) = serve("400 Bad Request", r#"{"error":"bad task"}"#);
    assert_eq!(
        request(&endpoint, "caller", "GET", "/api/health", None).unwrap_err(),
        "bad task"
    );
    server.join().unwrap().unwrap();

    let (endpoint, server) = serve("401 Unauthorized", "");
    let error = request(&endpoint, "caller", "GET", "/api/health", None).unwrap_err();
    assert!(error.contains("refused: 401"), "{error}");
    server.join().unwrap().unwrap();

    let (endpoint, server) = serve("502 Bad Gateway", "upstream broke");
    let error = request(&endpoint, "caller", "GET", "/api/health", None).unwrap_err();
    assert!(
        error.contains("502") && error.contains("upstream broke"),
        "{error}"
    );
    server.join().unwrap().unwrap();

    let (endpoint, server) = serve("200 OK", "not json");
    let error = request(&endpoint, "caller", "GET", "/api/health", None).unwrap_err();
    assert!(error.contains("response 200"), "{error}");
    server.join().unwrap().unwrap();
}

#[test]
fn lifecycle_commands_send_the_intended_status_and_note() {
    for (action, status, note) in [
        (UpdateAction::Accept, "accepted", None),
        (UpdateAction::Progress, "working", Some("café: halfway")),
        (UpdateAction::Finish, "done", Some("")),
        (UpdateAction::Fail, "failed", Some("build failed")),
    ] {
        let (endpoint, server) = serve("200 OK", r#"{"task":{"id":"t1","status":"done"}}"#);
        let result = RemoteCommand::Update {
            action,
            id: "t1".into(),
            note: note.map(str::to_owned),
            skip_checks: None,
            fields: Vec::new(),
        }
        .run(&endpoint, "agent", true);
        let request = server.join().unwrap().unwrap();
        result.unwrap();
        assert!(request.starts_with("POST /api/tasks/t1 HTTP/1.1\r\n"));
        let body: Value = serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(body["status"], status);
        assert_eq!(body["note"], json!(note));
    }
}

#[test]
fn lifecycle_commands_with_json_print_only_the_daemons_whole_reply() {
    const CHILD: &str = "SLOPCTL_TEST_LIFECYCLE_JSON";
    const END: &str = "END OF REPLY";
    const REPLY: &str = r#"{"task":{"id":"t1","from":"lead","to":"agent","status":"checking",
        "body":"Fix it.\nThen test it.","note":"halfway","created_ms":1,"updated_ms":2,
        "history":[{"sender":"agent","status":"accepted","timestamp_ms":1},
                   {"sender":"agent","status":"working","note":"halfway","timestamp_ms":2}],
        "result":[{"name":"verdict","kind":"choice","choices":["ok","bad"]}]}}"#;
    let actions = [
        UpdateAction::Accept,
        UpdateAction::Progress,
        UpdateAction::Finish,
        UpdateAction::Fail,
    ];
    // The commands write to the process's stdout, so a child runs them.
    if std::env::var_os(CHILD).is_some() {
        println!("{END}");
        for action in actions {
            let (endpoint, server) = serve("200 OK", REPLY);
            RemoteCommand::Update {
                action,
                id: "t1".into(),
                note: None,
                skip_checks: None,
                fields: Vec::new(),
            }
            .run(&endpoint, "agent", true)
            .unwrap();
            server.join().unwrap().unwrap();
            println!("{END}");
        }
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "tests::lifecycle_commands_with_json_print_only_the_daemons_whole_reply",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let printed: Vec<&str> = stdout.split(&format!("{END}\n")).collect();
    // The test harness's own lines surround the replies.
    let replies = &printed[1..printed.len() - 1];
    assert_eq!(replies.len(), actions.len(), "{stdout}");
    let (endpoint, server) = serve("200 OK", REPLY);
    let whole = request(&endpoint, "agent", "GET", "/api/tasks/t1", None).unwrap();
    server.join().unwrap().unwrap();
    assert_eq!(whole["task"]["body"], "Fix it.\nThen test it.");
    assert_eq!(whole["task"]["history"][1]["note"], "halfway");
    for reply in replies {
        let parsed: Value = serde_json::from_str(reply).unwrap_or_else(|e| panic!("{e}: {reply}"));
        assert_eq!(parsed, whole);
    }
}

#[test]
fn task_dispatch_uses_read_delete_and_prune_routes() {
    for (command, route, response) in [
        (
            RemoteCommand::Task { id: "t1".into() },
            "GET /api/tasks/t1",
            r#"{"task":{"id":"t1","status":"done"}}"#,
        ),
        (
            RemoteCommand::Wait { id: "t1".into() },
            "GET /api/tasks/t1",
            r#"{"task":{"id":"t1","status":"canceled"}}"#,
        ),
        (
            RemoteCommand::Remove { id: "t1".into() },
            "DELETE /api/tasks/t1",
            r#"{"task":{"id":"t1","status":"done"}}"#,
        ),
        (
            RemoteCommand::Prune { all: false },
            "DELETE /api/tasks",
            r#"{"removed":2}"#,
        ),
        (
            RemoteCommand::Prune { all: true },
            "DELETE /api/tasks?all=true",
            r#"{"removed":3}"#,
        ),
    ] {
        let (endpoint, server) = serve("200 OK", response);
        let result = command.run(&endpoint, "agent", true);
        let request = server.join().unwrap().unwrap();
        result.unwrap();
        assert!(
            request.starts_with(&format!("{route} HTTP/1.1\r\n")),
            "{request}"
        );
    }
}

/// What `run` prints, from a run of `test` alone in a child process, which ends here.
fn printed(test: &str, run: impl FnOnce()) -> String {
    const CHILD: &str = "SLOPCTL_TEST_PRINTED";
    if std::env::var_os(CHILD).is_some() {
        println!("BEGIN OUTPUT");
        run();
        println!("END OUTPUT");
        std::process::exit(0);
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env(CHILD, "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{stdout}");
    let (_, rest) = stdout.split_once("BEGIN OUTPUT\n").unwrap();
    rest.split_once("END OUTPUT\n").unwrap().0.to_owned()
}

fn print_reply(command: RemoteCommand, json: bool, reply: &str) {
    let (endpoint, server) = serve("200 OK", reply);
    let result = command.run(&endpoint, "agent", json);
    server.join().unwrap().unwrap();
    result.unwrap();
}

#[test]
fn task_wait_prints_the_result_and_not_the_task_text() {
    let reply = r#"{"task":{"id":"t1","from":"alice","to":"bob","status":"done",
        "body":"The long brief.\nIts second line.","note":"All good.\n\nChecks passed: lint.",
        "created_ms":1,"updated_ms":2,"worker_warning":"worker is idle",
        "worker":{"session":"bob","parent":"alice","durable":false},
        "history":[{"sender":"bob","status":"working","timestamp_ms":1,"note":"Half way."},
                   {"sender":"slopd","status":"done","timestamp_ms":2,"note":"All good.\n\nChecks passed: lint."}],
        "result":[{"name":"verdict","kind":"choice","choices":["pass","fail"]}],
        "fields_json":"{\"verdict\":\"pass\"}"}}"#;
    let output = printed(
        "tests::task_wait_prints_the_result_and_not_the_task_text",
        || {
            print_reply(RemoteCommand::Wait { id: "t1".into() }, false, reply);
            for (command, json) in [
                (RemoteCommand::Wait { id: "t1".into() }, true),
                (RemoteCommand::Task { id: "t1".into() }, false),
            ] {
                println!("NEXT");
                print_reply(command, json, reply);
            }
        },
    );
    let parts: Vec<&str> = output.split("NEXT\n").collect();
    let (status, result) = parts[0].split_once('\n').unwrap();
    assert!(status.starts_with("t1  alice -> bob  [done]"), "{status}");
    assert_eq!(
        result,
        "  All good.\n  \n  Checks passed: lint.\n  result\n    verdict (pass|fail) = pass\n  worker is idle\n"
    );
    // The whole task stays in JSON and in `task show`.
    for whole in &parts[1..] {
        for text in ["The long brief.", "Its second line.", "Half way."] {
            assert!(whole.contains(text), "{whole}");
        }
    }
}

#[test]
fn task_wait_prints_the_last_report_and_the_reason_of_a_canceled_task() {
    let output = printed(
        "tests::task_wait_prints_the_last_report_and_the_reason_of_a_canceled_task",
        || {
            print_reply(
                RemoteCommand::Wait { id: "t1".into() },
                false,
                r#"{"task":{"id":"t1","from":"alice","to":"bob","status":"canceled",
                    "body":"The brief.","note":"Half way.","created_ms":1,"updated_ms":2,
                    "history":[{"sender":"bob","status":"working","timestamp_ms":1,"note":"Half way."},
                               {"sender":"alice","status":"canceled","timestamp_ms":2,"note":"Not needed."}]}}"#,
            );
        },
    );
    let (_, result) = output.split_once('\n').unwrap();
    assert_eq!(result, "  Half way.\n  Not needed.\n");
}

#[test]
fn a_created_task_prints_without_the_text_the_caller_passed() {
    let task = r#"{"id":"t1","from":"alice","to":"bob","status":"queued",
        "body":"The long brief.\nIts second line.","created_ms":1,"updated_ms":1,
        "result":[{"name":"verdict","kind":"text"}],"worker_slot_ahead":2,
        "worker":{"session":"bob","parent":"alice","durable":true}}"#;
    let commands = [
        (
            "worker spawn --project repo --template agent review",
            format!(r#"{{"task":{task},"worker":{{"name":"bob","session":"bob"}}}}"#),
        ),
        ("task delegate bob review", format!(r#"{{"task":{task}}}"#)),
    ];
    let output = printed(
        "tests::a_created_task_prints_without_the_text_the_caller_passed",
        || {
            for ((command, reply), json) in commands.iter().flat_map(|c| [(c, false), (c, true)]) {
                let Command::Remote(command) = parse_command(&words(command)).unwrap() else {
                    panic!("expected command")
                };
                print_reply(command, json, reply);
                println!("NEXT");
            }
        },
    );
    let parts: Vec<&str> = output.split_terminator("NEXT\n").collect();
    assert_eq!(parts.len(), 4);
    for (shown, worker) in [(parts[0], "worker   bob\n"), (parts[2], "")] {
        let (status, rest) = shown.split_once('\n').unwrap();
        assert!(status.starts_with("t1  alice -> bob  [queued]"), "{status}");
        assert_eq!(
            rest,
            format!(
                "  waiting for a worker slot (2 ahead)\n{worker}next     slopctl task wait t1\n"
            )
        );
    }
    for whole in [parts[1], parts[3]] {
        assert!(
            whole.contains("The long brief.\\nIts second line."),
            "{whole}"
        );
    }
}

#[test]
fn template_lookup_respects_caller_scope_and_encodes_project() {
    for (caller, route) in [
        ("host", "/api/templates"),
        ("agent", "/api/templates/spawnable"),
    ] {
        for show in [false, true] {
            let (endpoint, server) = serve("200 OK", r#"{"templates":[{"name":"coder"}]}"#);
            let project = Some("a & café/?".into());
            let command = if show {
                RemoteCommand::TemplateShow {
                    name: "coder".into(),
                    project,
                }
            } else {
                RemoteCommand::Templates { project }
            };
            let result = command.run(&endpoint, caller, true);
            let request = server.join().unwrap().unwrap();
            result.unwrap();
            assert!(
                request.starts_with(&format!(
                    "GET {route}?project=a%20%26%20caf%C3%A9%2F%3F HTTP/1.1\r\n"
                )),
                "{request}"
            );
        }
    }
    let (endpoint, server) = serve("200 OK", r#"{"templates":[]}"#);
    let result = RemoteCommand::TemplateShow {
        name: "missing".into(),
        project: None,
    }
    .run(&endpoint, "agent", true);
    server.join().unwrap().unwrap();
    assert_eq!(result, Err("no accessible agent template: missing".into()));
}

#[test]
fn command_dispatch_propagates_daemon_rejection() {
    let (endpoint, server) = serve("403 Forbidden", r#"{"error":"outside grant"}"#);
    let result = RemoteCommand::Delegate {
        card: None,
        to: "other".into(),
        body: "do work".into(),
        result: Vec::new(),
    }
    .run(&endpoint, "agent", true);
    let request = server.join().unwrap().unwrap();
    assert!(result.unwrap_err().contains("outside grant"));
    let body: Value = serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body["to"], "other");
    assert_eq!(body["body"], "do work");
}

#[test]
fn construction_commands_report_missing_values_and_unknown_options() {
    for input in [
        "worker spawn --project",
        "worker spawn --project repo --template",
        "worker spawn --project repo work",
        "worker spawn --project repo --template coder",
        "agent create",
        "agent create worker --project",
        "agent create worker --template",
        "agent create worker --template coder",
        "agent create worker --project repo",
        "agent create worker --unknown",
        "agent delete worker",
        "template show",
        "template show coder --project",
        "template list --project",
        "template show coder --unknown",
        "template list --project repo extra",
        "template delete coder",
        "sandbox inspect",
        "sandbox inspect agent extra",
        "sandbox delete agent",
    ] {
        let error = parse_command_with_task_id(&words(input), None).unwrap_err();
        assert!(error.contains("error:"), "{input}: {error}");
    }
}

#[test]
fn agent_create_preserves_names_and_defaults_to_stopped() {
    assert_eq!(
        parse_command(&[
            "agent".into(),
            "create".into(),
            "review worker".into(),
            "--template".into(),
            "team/café".into(),
            "--project".into(),
            "my repo".into(),
        ]),
        Ok(Command::Remote(RemoteCommand::AgentCreate {
            name: "review worker".into(),
            project: "my repo".into(),
            template: "team/café".into(),
            start: false,
        }))
    );
}

#[test]
fn agent_creation_encodes_template_path_and_preserves_body_fields() {
    let (endpoint, server) = serve("200 OK", r#"{"session":"review worker"}"#);
    let result = run_agent_create(
        &endpoint,
        "host",
        true,
        "review worker",
        "my repo",
        "team/café?x#y",
        false,
    );
    let request = server.join().unwrap().unwrap();
    result.unwrap();
    assert!(
        request.starts_with("POST /api/templates/team%2Fcaf%C3%A9%3Fx%23y/create HTTP/1.1\r\n")
    );
    let body: Value = serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body["name"], "review worker");
    assert_eq!(body["project"], "my repo");
    assert_eq!(body["start"], false);
}

#[test]
fn worktree_options_preserve_selection_and_reject_ambiguous_requests() {
    assert_eq!(
        parse_command(&words(
            "worker spawn --project repo --template codex --worktree feature task"
        )),
        Ok(Command::Remote(RemoteCommand::Spawn(SpawnArgs {
            card: None,
            name: Default::default(),
            project: "repo".into(),
            template: "codex".into(),
            durable: true,
            body: "task".into(),
            worktree: "feature".into(),
            result: Vec::new(),
        })))
    );
    parse_command(&words(
        "worker spawn --project repo --template codex --worktree abc --new-worktree task",
    ))
    .unwrap_err();
    parse_command(&words(
        "worker spawn --project repo --template codex --base HEAD task",
    ))
    .unwrap_err();
    assert_eq!(
        parse_command(&words("worktree remove abc --project repo")),
        Ok(Command::Remote(RemoteCommand::Worktree(
            crate::commands::WorktreeArgs::Remove {
                project: "repo".into(),
                targets: vec!["abc".into()],
                options: Default::default(),
            }
        )))
    );
    let Ok(Command::Remote(RemoteCommand::Worktree(crate::commands::WorktreeArgs::Remove {
        targets,
        options,
        ..
    }))) = parse_command(&words(
        "worktree remove agent-* abc --project repo --delete-files --delete-branch --force",
    ))
    else {
        panic!("removal options did not parse");
    };
    assert_eq!(targets, ["agent-*", "abc"]);
    assert!(options.delete_files && options.delete_branch && options.force);
    parse_command(&words("worktree remove --project repo")).unwrap_err();
    assert_eq!(
        parse_command(&words("worktree rename abc --project repo --name feature")),
        Ok(Command::Remote(RemoteCommand::Worktree(
            crate::commands::WorktreeArgs::Rename {
                project: "repo".into(),
                id: "abc".into(),
                name: "feature".into(),
            }
        )))
    );
}

#[test]
fn request_rejects_a_literal_plain_http_refusal() {
    let (endpoint, server) = serve_raw("502 Bad Gateway", "text/plain", b"upstream broke");
    let error = request(&endpoint, "caller", "GET", "/api/health", None).unwrap_err();
    assert!(
        error.contains("502") && error.contains("expected Protobuf"),
        "{error}"
    );
    server.join().unwrap().unwrap();
}

#[test]
fn worktree_rename_dispatches_put_with_encoded_identity_and_body() {
    let (endpoint, server) = serve("200 OK", r#"{"id":"tree","name":"renamed"}"#);
    let command = parse_command_with_task_id(
        &words("worktree rename tree/one --project=my/repo --name=renamed"),
        None,
    )
    .unwrap();
    let Command::Remote(command) = command else {
        panic!("expected remote command")
    };
    let result = command.run(&endpoint, "host", true);
    let received = server.join().unwrap().unwrap();
    result.unwrap();
    assert!(received.starts_with("PUT /api/worktrees/tree%2Fone?project=my%2Frepo HTTP/1.1\r\n"));
    let body: Value = serde_json::from_str(received.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body["name"], "renamed");
}

#[test]
fn sandbox_inspection_encodes_the_session_as_one_segment() {
    let (endpoint, server) = serve("200 OK", r#"{"session":"agent","host":true}"#);
    let result = RemoteCommand::SandboxInspect {
        name: "a/b?c#d%".into(),
    }
    .run(&endpoint, "host", true);
    let received = server.join().unwrap().unwrap();
    result.unwrap();
    assert!(received.starts_with("GET /api/sessions/a%2Fb%3Fc%23d%25/sandbox HTTP/1.1\r\n"));
}

#[test]
fn construction_options_reject_flags_as_values_and_accept_inline_dash_values() {
    for flag in ["--project", "--template"] {
        for next in ["--project", "--template", "--start", "--"] {
            parse_command_with_task_id(&words(&format!("agent create n {flag} {next}")), None)
                .unwrap_err();
        }
    }
    for flag in ["--project", "--template", "--worktree"] {
        for next in ["--one-shot", "--worktree", "--"] {
            parse_command_with_task_id(
                &words(&format!(
                    "worker spawn --project p --template t {flag} {next} task"
                )),
                None,
            )
            .unwrap_err();
        }
    }
    for action in ["list", "create", "rename id", "remove id"] {
        parse_command_with_task_id(&words(&format!("worktree {action}")), None).unwrap_err();
        parse_command_with_task_id(
            &words(&format!("worktree {action} --project --name n")),
            None,
        )
        .unwrap_err();
    }
    parse_command_with_task_id(&words("worktree rename id --project p"), None).unwrap_err();
    assert_eq!(
        parse_command_with_task_id(
            &words("agent create n --project=--start --template=-t"),
            None
        ),
        Ok(Command::Remote(RemoteCommand::AgentCreate {
            name: "n".into(),
            project: "--start".into(),
            template: "-t".into(),
            start: false
        }))
    );
    let command = parse_command_with_task_id(
        &words("worker spawn --project=-p --template=-t --worktree=-n -- --one-shot task"),
        None,
    )
    .unwrap();
    match command {
        Command::Remote(RemoteCommand::Spawn(SpawnArgs {
            project,
            template,
            body,
            worktree,
            ..
        })) => {
            assert_eq!(project, "-p");
            assert_eq!(template, "-t");
            assert_eq!(worktree, "-n");
            assert_eq!(body, "--one-shot task");
        }
        other => panic!("unexpected {other:?}"),
    }
    parse_command_with_task_id(
        &words("worktree create --project=-p --name=-n --base=-b --path=/-d"),
        None,
    )
    .unwrap();
}

/// A durable worker's launch task A is done; its parent then delegated B (SW-455).
/// The daemon answers `direction=received`, so the worker's own sent tasks never appear.
const MAILBOX: &str = r#"{"tasks":[
  {"id":"A","from":"lead","to":"agent","status":"done","created_ms":1},
  {"id":"B","from":"lead","to":"agent","status":"queued","created_ms":2}]}"#;

#[test]
fn idless_updates_act_on_the_open_received_task_not_the_finished_launch_task() {
    let (endpoint, server) = http_fixture::serve_sequence(vec![
        ("200 OK", MAILBOX.to_owned()),
        (
            "200 OK",
            r#"{"task":{"id":"B","status":"done"}}"#.to_owned(),
        ),
    ]);
    RemoteCommand::Update {
        action: UpdateAction::Finish,
        id: TaskRef::Current {
            launch: Some("A".into()),
        },
        note: Some("B result".into()),
        skip_checks: None,
        fields: Vec::new(),
    }
    .run(&endpoint, "agent", true)
    .unwrap();
    let requests = server.join().unwrap().unwrap();
    assert!(
        requests.starts_with("GET /api/tasks?direction=received "),
        "{requests}"
    );
    assert!(requests.contains("POST /api/tasks/B "), "{requests}");
    assert!(!requests.contains("/api/tasks/A "), "{requests}");
}

#[test]
fn idless_updates_fall_back_to_the_launch_task_or_refuse_to_choose() {
    // Nothing open: the launch task, so a finished result can still be replaced.
    let (endpoint, server) = http_fixture::serve_sequence(vec![
        (
            "200 OK",
            r#"{"tasks":[{"id":"A","from":"lead","to":"agent","status":"done"}]}"#.to_owned(),
        ),
        (
            "200 OK",
            r#"{"task":{"id":"A","status":"done"}}"#.to_owned(),
        ),
    ]);
    RemoteCommand::Task {
        id: TaskRef::Current {
            launch: Some("A".into()),
        },
    }
    .run(&endpoint, "agent", true)
    .unwrap();
    let requests = server.join().unwrap().unwrap();
    assert!(requests.contains("GET /api/tasks/A "), "{requests}");

    // Several open: the caller must pass --id; nothing is updated.
    let (endpoint, server) = http_fixture::serve_sequence(vec![(
        "200 OK",
        MAILBOX.replace(r#""status":"done""#, r#""status":"working""#),
    )]);
    let error = RemoteCommand::Update {
        action: UpdateAction::Finish,
        id: TaskRef::Current {
            launch: Some("A".into()),
        },
        note: None,
        skip_checks: None,
        fields: Vec::new(),
    }
    .run(&endpoint, "agent", true)
    .unwrap_err();
    server.join().unwrap().unwrap();
    assert!(error.contains("2 open tasks"), "{error}");
    assert!(error.contains("B (queued, from lead)"), "{error}");
    assert!(error.contains("Pass --id ID"), "{error}");

    // Nothing open and no launch task.
    let (endpoint, server) =
        http_fixture::serve_sequence(vec![("200 OK", r#"{"tasks":[]}"#.to_owned())]);
    let error = RemoteCommand::Task {
        id: TaskRef::Current { launch: None },
    }
    .run(&endpoint, "agent", true)
    .unwrap_err();
    server.join().unwrap().unwrap();
    assert!(error.contains("no open task"), "{error}");
}

#[test]
fn injected_task_updates_preserve_notes_and_allow_explicit_targeting() {
    for (verb, action) in [
        ("accept", UpdateAction::Accept),
        ("progress", UpdateAction::Progress),
        ("finish", UpdateAction::Finish),
        ("fail", UpdateAction::Fail),
    ] {
        let current = || TaskRef::Current {
            launch: Some("injected".into()),
        };
        for (tail, id, note) in [
            ("", current(), None),
            ("Reviewing", current(), Some("Reviewing")),
            ("Reviewing the code", current(), Some("Reviewing the code")),
            (
                "--id other Reviewing the code",
                "other".into(),
                Some("Reviewing the code"),
            ),
            ("--id=other", "other".into(), None),
            ("-- --help", current(), Some("--help")),
        ] {
            // Build the action each time because it is an owned command value.
            let parsed = parse_command_with_task_id(
                &words(&format!("task {verb} {tail}")),
                Some("injected"),
            )
            .unwrap();
            match parsed {
                Command::Remote(RemoteCommand::Update {
                    action: actual,
                    id: actual_id,
                    note: actual_note,
                    skip_checks: None,
                    fields,
                }) if fields.is_empty() => {
                    assert_eq!(actual, action);
                    assert_eq!(actual_id, id);
                    assert_eq!(actual_note.as_deref(), note);
                }
                other => panic!("unexpected {other:?}"),
            }
        }
    }
    parse_command_with_task_id(&words("task progress --id"), Some("injected")).unwrap_err();
}

#[test]
fn partial_task_prune_reports_failure_after_preserving_response_details() {
    let (endpoint, server) = serve(
        "200 OK",
        r#"{"removed":1,"committed":["a"],"failed":[{"id":"b","error":"disk full"}],"unattempted":["c"]}"#,
    );
    let result = RemoteCommand::Prune { all: true }.run(&endpoint, "host", true);
    server.join().unwrap().unwrap();
    assert!(
        result
            .unwrap_err()
            .contains("1 committed, 1 failed, 1 unattempted")
    );
}

#[test]
fn sidecar_logs_read_the_docker_container() {
    let options = LogsOptions {
        mode: crate::shared::application_paths::Mode::Sidecar,
        lines: 17,
        follow: true,
    };
    let daemon = source_command(options);
    assert_eq!(daemon.get_program(), "docker");
    let args = daemon
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert_eq!(&args[..4], ["logs", "--tail", "17", "--follow"]);
}

#[test]
fn authenticated_requests_never_follow_redirects() {
    for status in [
        "301 Moved Permanently",
        "302 Found",
        "303 See Other",
        "307 Temporary Redirect",
        "308 Permanent Redirect",
    ] {
        for (method, path, body) in [
            ("GET", "/api/health", None),
            ("DELETE", "/api/sessions/target", None),
            (
                "POST",
                "/api/tasks",
                Some(json!({"to":"host","body":"check"})),
            ),
            ("PUT", "/api/config", Some(json!({"text":""}))),
        ] {
            let (location, stop, destination) = http_fixture::redirect_target();
            let (endpoint, server) = http_fixture::serve_redirect(status, &location);
            request(&endpoint, "host", method, path, body).unwrap_err();
            let received = server.join().unwrap().unwrap();
            assert!(
                received
                    .to_ascii_lowercase()
                    .contains("x-slop-token: secret\r\n")
            );
            stop.send(()).unwrap();
            assert!(!destination.join().unwrap(), "{method} followed {status}");
        }
    }
}

fn parse_inbox(args: &[String]) -> Result<InboxFilter, String> {
    let mut command = words("task list");
    command.extend_from_slice(args);
    match parse_command(&command)? {
        Command::Remote(RemoteCommand::Inbox { filter }) => Ok(filter),
        _ => Err("expected inbox".into()),
    }
}

#[test]
fn global_options_keep_endpoint_mode_and_forwarded_text_boundaries() {
    let parsed = crate::cli::parse(words("worker spawn --project p --template t --json --endpoint tank --sidecar fix -- --json --endpoint literal --sidecar"), None).unwrap();
    assert!(parsed.json);
    assert_eq!(parsed.mode, application_paths::Mode::Sidecar);
    assert_eq!(parsed.endpoint.as_deref(), Some("tank"));
    let Command::Remote(RemoteCommand::Spawn(args)) = parsed.command else {
        panic!("expected spawn")
    };
    assert_eq!(args.body, "fix -- --json --endpoint literal --sidecar");
    for input in [
        "--endpoint ../outside status",
        "--endpoint a --endpoint b status",
        "--endpoint",
    ] {
        assert!(crate::cli::parse(words(input), None).is_err(), "{input}");
    }
}

#[test]
fn path_and_log_queries_resolve_without_loading_an_endpoint() {
    let parsed = crate::cli::parse(
        words("paths endpoint --sidecar --endpoint tank --json"),
        None,
    )
    .unwrap();
    assert!(parsed.json);
    assert_eq!(parsed.endpoint.as_deref(), Some("tank"));
    assert_eq!(parsed.mode, application_paths::Mode::Sidecar);
    assert_eq!(
        parsed.command,
        Command::Paths {
            name: "endpoint".into()
        }
    );
    let parsed = crate::cli::parse(words("logs --sidecar -n 1"), None).unwrap();
    assert_eq!(
        parsed.command,
        Command::Logs {
            options: LogsOptions {
                mode: application_paths::Mode::Sidecar,
                lines: 1,
                follow: false,
            }
        }
    );
}

#[test]
fn version_and_help_are_successful_display_requests() {
    let Command::Help { usage } = parse_command(&words("--version")).unwrap() else {
        panic!("expected version")
    };
    assert_eq!(
        usage.to_string(),
        format!("slopctl {}\n", env!("SLOPWORLD_VERSION"))
    );
    let Command::Help { usage } = parse_command(&[]).unwrap() else {
        panic!("expected help")
    };
    let usage = usage.to_string();
    assert!(usage.contains("--endpoint"));
    assert!(usage.contains("--json"));
}

#[test]
fn worktree_create_defaults_omit_optional_values_but_reject_empty_options() {
    let Command::Remote(RemoteCommand::Worktree(crate::commands::WorktreeArgs::Create {
        name,
        base,
        path,
        ..
    })) = parse_command(&words("worktree create --project repo")).unwrap()
    else {
        panic!("expected create")
    };
    assert_eq!((name, base, path), (None, None, None));
    for input in [
        "worktree create --project=",
        "worktree create --project p --name=",
        "worker spawn --project= --template t task",
        "agent create n --project p --template=",
    ] {
        assert!(parse_command(&words(input)).is_err(), "{input}");
    }
}

#[test]
fn injected_notes_preserve_a_literal_leading_delimiter() {
    let command =
        parse_command_with_task_id(&words("task progress -- -- --help"), Some("injected")).unwrap();
    assert_eq!(
        command,
        Command::Remote(RemoteCommand::Update {
            action: UpdateAction::Progress,
            id: TaskRef::Current {
                launch: Some("injected".into())
            },
            note: Some("-- --help".into()),
            skip_checks: None,
            fields: Vec::new(),
        })
    );
}

#[test]
fn config_values_preserve_negative_numbers_and_literal_flags() {
    for text in ["-1", "--help", ""] {
        let mut args = words("config set defaults.title_interval");
        if text.starts_with("--") {
            args.push("--".into());
        }
        args.push(text.into());
        assert_eq!(
            parse_command(&args),
            Ok(Command::Remote(RemoteCommand::Config(
                crate::commands::ConfigArgs::Set {
                    key: "defaults.title_interval".into(),
                    value: text.into()
                }
            )))
        );
    }
}

#[test]
fn worker_spawn_accepts_custom_name_before_task_text() {
    let parsed = parse_command(&words(
        "worker spawn --name review-build --project repo --template review inspect this",
    ))
    .unwrap();
    let Command::Remote(RemoteCommand::Spawn(args)) = parsed else {
        panic!("expected worker spawn");
    };
    assert_eq!(args.name, "review-build");
    assert_eq!(args.body, "inspect this");
}

#[test]
fn linked_spawn_and_delegation_report_created_task_if_linking_fails() {
    for command in [
        "worker spawn --project repo --template agent --card SW-42 review",
        "task delegate --card SW-42 agent review",
    ] {
        let (endpoint, server) = http_fixture::serve_sequence(vec![
            (
                "200 OK",
                r#"{"can_write":true,"boards":[{"id":"project","columns":[{"cards":[{"key":"SW-42"}]}]}]}"#.into(),
            ),
            ("200 OK", r#"{"task":{"id":"existing"}}"#.into()),
            ("403 Forbidden", r#"{"error":"denied"}"#.into()),
        ]);
        let Command::Remote(cmd) = parse_command(&words(command)).unwrap() else {
            panic!("expected command")
        };
        let error = cmd.run(&endpoint, "agent", true).unwrap_err();
        assert!(error.contains("task existing"), "{error}");
        let requests = server.join().unwrap().unwrap();
        assert_eq!(requests.matches("POST ").count(), 2);
        assert!(requests.contains(r#""text":"existing""#));
    }
}

#[test]
fn read_only_card_cannot_start_a_linked_assignment() {
    let (endpoint, server) = serve("200 OK", r#"{"can_write":false,"boards":[]}"#);
    let Command::Remote(cmd) =
        parse_command(&words("task delegate --card SW-42 agent review")).unwrap()
    else {
        panic!("expected delegation")
    };
    assert_eq!(
        cmd.run(&endpoint, "agent", true).unwrap_err(),
        "board write access required"
    );
    assert!(
        server
            .join()
            .unwrap()
            .unwrap()
            .starts_with("GET /api/boards")
    );
}

#[test]
fn wait_outlasts_dropped_connections_gateway_errors_and_unknown_statuses() {
    use http_fixture::Response;
    let task =
        |status: &str| Response::Wire(format!(r#"{{"task":{{"id":"t1","status":"{status}"}}}}"#));
    let (endpoint, server) = http_fixture::serve_responses(vec![
        ("200 OK", task("working")),
        ("200 OK", Response::Close),
        (
            "502 Bad Gateway",
            Response::Raw("text/plain".into(), b"upstream restarting".to_vec()),
        ),
        (
            "503 Service Unavailable",
            Response::Wire(r#"{"error":"starting"}"#.into()),
        ),
        ("200 OK", task("reviewing")),
        ("200 OK", task("done")),
    ]);
    let task = wait_for_task(&endpoint, "caller", "t1", Duration::ZERO).unwrap();
    assert_eq!(task["task"]["status"], "done");
    let requests = server.join().unwrap().unwrap();
    assert_eq!(requests.matches("GET /api/tasks/t1 ").count(), 6);
}

#[test]
fn wait_rereads_a_rotated_token_and_stops_on_an_unchanged_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("local.toml");
    let (mut endpoint, server) = http_fixture::serve_sequence(vec![
        ("401 Unauthorized", r#"{"error":"bad token"}"#.into()),
        ("200 OK", r#"{"task":{"id":"t1","status":"done"}}"#.into()),
    ]);
    std::fs::write(
        &path,
        format!("url = '{}'\ntoken = 'rotated'\n", endpoint.url),
    )
    .unwrap();
    endpoint.source = Some(path.clone());
    let task = wait_for_task(&endpoint, "caller", "t1", Duration::ZERO).unwrap();
    assert_eq!(task["task"]["status"], "done");
    let requests = server.join().unwrap().unwrap().to_lowercase();
    let refused = requests.find("x-slop-token: secret\r\n").unwrap();
    let retried = requests.find("x-slop-token: rotated\r\n").unwrap();
    assert!(refused < retried, "{requests}");

    let (mut endpoint, server) =
        http_fixture::serve("401 Unauthorized", r#"{"error":"bad token"}"#);
    std::fs::write(
        &path,
        format!("url = '{}'\ntoken = 'secret'\n", endpoint.url),
    )
    .unwrap();
    endpoint.source = Some(path);
    assert_eq!(
        wait_for_task(&endpoint, "caller", "t1", Duration::ZERO).unwrap_err(),
        "bad token"
    );
    server.join().unwrap().unwrap();

    let (endpoint, server) = http_fixture::serve("401 Unauthorized", r#"{"error":"bad token"}"#);
    assert_eq!(
        wait_for_task(&endpoint, "caller", "t1", Duration::ZERO).unwrap_err(),
        "bad token"
    );
    server.join().unwrap().unwrap();
}

#[test]
fn wait_reports_the_last_status_when_the_task_is_removed_mid_wait() {
    let (endpoint, server) = http_fixture::serve_sequence(vec![
        (
            "200 OK",
            r#"{"task":{"id":"t1","status":"working"}}"#.into(),
        ),
        (
            "404 Not Found",
            r#"{"error":"Task t1 was not found."}"#.into(),
        ),
    ]);
    let error = wait_for_task(&endpoint, "caller", "t1", Duration::ZERO).unwrap_err();
    server.join().unwrap().unwrap();
    assert!(
        error.contains("removed while waiting") && error.contains("last seen status was working"),
        "{error}"
    );

    let (endpoint, server) = serve("404 Not Found", r#"{"error":"Task t1 was not found."}"#);
    let error = wait_for_task(&endpoint, "caller", "t1", Duration::ZERO).unwrap_err();
    server.join().unwrap().unwrap();
    assert_eq!(error, "Task t1 was not found.");
}

#[test]
fn task_routes_encode_ids_as_one_segment() {
    for (command, route, response) in [
        (
            RemoteCommand::Task { id: "a/b".into() },
            "GET /api/tasks/a%2Fb",
            r#"{"task":{"id":"a/b","status":"done"}}"#,
        ),
        (
            RemoteCommand::Wait {
                id: "a?all=true".into(),
            },
            "GET /api/tasks/a%3Fall%3Dtrue",
            r#"{"task":{"id":"a?all=true","status":"done"}}"#,
        ),
        (
            RemoteCommand::Remove {
                id: "x?all=true".into(),
            },
            "DELETE /api/tasks/x%3Fall%3Dtrue",
            r#"{"task":{"id":"x?all=true","status":"done"}}"#,
        ),
        (
            RemoteCommand::Update {
                action: UpdateAction::Finish,
                id: "a/b".into(),
                note: None,
                skip_checks: None,
                fields: Vec::new(),
            },
            "POST /api/tasks/a%2Fb",
            r#"{"task":{"id":"a/b","status":"done"}}"#,
        ),
        (
            RemoteCommand::Followup {
                id: "a/b".into(),
                body: "check".into(),
            },
            "POST /api/tasks/a%2Fb/followup",
            r#"{"ok":true}"#,
        ),
    ] {
        let (endpoint, server) = serve("200 OK", response);
        let result = command.run(&endpoint, "agent", true);
        let request = server.join().unwrap().unwrap();
        result.unwrap();
        assert!(
            request.starts_with(&format!("{route} HTTP/1.1\r\n")),
            "{request}"
        );
    }
}

#[test]
fn single_cancel_fails_for_an_absent_task_and_accepts_an_already_canceled_one() {
    let (endpoint, server) = serve("200 OK", r#"{"absent":["t1"],"tasks":[]}"#);
    let error = RemoteCommand::Cancel { id: "t1".into() }
        .run(&endpoint, "agent", false)
        .unwrap_err();
    server.join().unwrap().unwrap();
    assert!(error.contains("task t1 not found"), "{error}");

    let (endpoint, server) = serve(
        "200 OK",
        r#"{"unchanged":["t1"],"tasks":[{"id":"t1","status":"canceled"}]}"#,
    );
    RemoteCommand::Cancel { id: "t1".into() }
        .run(&endpoint, "agent", false)
        .unwrap();
    assert!(
        server
            .join()
            .unwrap()
            .unwrap()
            .starts_with("POST /api/tasks/cancel ")
    );
}

#[test]
fn card_links_post_the_resolved_card_id_for_a_case_insensitive_key() {
    for command in [
        "worker spawn --project repo --template agent --card sw-42 review",
        "task delegate --card sw-42 agent review",
    ] {
        let (endpoint, server) = http_fixture::serve_sequence(vec![
            (
                "200 OK",
                r#"{"can_write":true,"boards":[{"id":"project","columns":[{"cards":[{"id":"card-1","key":"SW-42"}]}]}]}"#.into(),
            ),
            ("200 OK", r#"{"task":{"id":"created"}}"#.into()),
            ("200 OK", r#"{"can_write":true,"boards":[]}"#.into()),
        ]);
        let Command::Remote(cmd) = parse_command(&words(command)).unwrap() else {
            panic!("expected command")
        };
        cmd.run(&endpoint, "agent", true).unwrap();
        let requests = server.join().unwrap().unwrap();
        let link = requests.rsplit("POST /api/boards ").next().unwrap();
        assert!(link.contains(r#""card":"card-1""#), "{link}");
        assert!(!link.contains("sw-42"), "{link}");
    }
}

#[test]
fn wait_waits_for_the_descriptor_rewrite_after_a_rotation_401() {
    // The first re-read still holds the refused token.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("local.toml");
    let (mut endpoint, server) = http_fixture::serve_sequence(vec![
        ("401 Unauthorized", r#"{"error":"bad token"}"#.into()),
        ("200 OK", r#"{"task":{"id":"t1","status":"done"}}"#.into()),
    ]);
    let descriptor = |token: &str| format!("url = '{}'\ntoken = '{token}'\n", endpoint.url);
    std::fs::write(&path, descriptor("secret")).unwrap();
    endpoint.source = Some(path.clone());
    let rotated = descriptor("rotated");
    let rewrite = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        std::fs::write(&path, rotated).unwrap();
    });
    let task = wait_for_task(&endpoint, "caller", "t1", Duration::from_millis(50)).unwrap();
    rewrite.join().unwrap();
    assert_eq!(task["task"]["status"], "done");
    let requests = server.join().unwrap().unwrap().to_lowercase();
    assert!(requests.contains("x-slop-token: rotated\r\n"), "{requests}");
}

#[test]
fn wait_fails_fast_when_the_daemon_was_never_reachable() {
    // Reserved, so never handed to another test's server as a freed port could be.
    let url = "http://127.0.0.1:1".to_owned();
    let endpoint = Endpoint {
        url,
        token: "secret".into(),
        source: None,
    };
    let started = std::time::Instant::now();
    wait_for_task(&endpoint, "caller", "t1", Duration::from_secs(1)).unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn wait_rides_out_a_first_poll_daemon_or_gateway_error() {
    use http_fixture::Response;
    let (endpoint, server) = http_fixture::serve_responses(vec![
        (
            "503 Service Unavailable",
            Response::Wire(r#"{"error":"starting"}"#.into()),
        ),
        (
            "502 Bad Gateway",
            Response::Raw("text/plain".into(), b"upstream restarting".to_vec()),
        ),
        (
            "200 OK",
            Response::Wire(r#"{"task":{"id":"t1","status":"done"}}"#.into()),
        ),
    ]);
    let task = wait_for_task(&endpoint, "caller", "t1", Duration::ZERO).unwrap();
    assert_eq!(task["task"]["status"], "done");
    server.join().unwrap().unwrap();
}

#[test]
fn wait_fails_fast_when_the_url_serves_an_ordinary_web_page() {
    let (endpoint, server) = http_fixture::serve_raw("200 OK", "text/html", b"<html></html>");
    let started = std::time::Instant::now();
    let error = wait_for_task(&endpoint, "caller", "t1", Duration::from_secs(1)).unwrap_err();
    assert!(error.contains("expected Protobuf"), "{error}");
    assert!(started.elapsed() < Duration::from_secs(20));
    server.join().unwrap().unwrap();
}

#[test]
fn wait_follows_a_moved_descriptor_during_an_outage() {
    use http_fixture::Response;
    let (mut old, old_server) = http_fixture::serve_responses(vec![
        (
            "200 OK",
            Response::Wire(r#"{"task":{"id":"t1","status":"working"}}"#.into()),
        ),
        ("200 OK", Response::Close),
    ]);
    let (moved, moved_server) =
        http_fixture::serve("200 OK", r#"{"task":{"id":"t1","status":"done"}}"#);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("local.toml");
    std::fs::write(&path, format!("url = '{}'\ntoken = 'secret'\n", moved.url)).unwrap();
    old.source = Some(path);
    let task = wait_for_task(&old, "caller", "t1", Duration::ZERO).unwrap();
    assert_eq!(task["task"]["status"], "done");
    old_server.join().unwrap().unwrap();
    moved_server.join().unwrap().unwrap();
}

#[test]
fn finish_skips_checks_with_a_reason_before_the_result_text() {
    assert_eq!(
        parse_command(&words(
            "task finish --id t1 --skip-checks docs Updated the guide --skip-checks x"
        )),
        Ok(Command::Remote(RemoteCommand::Update {
            action: UpdateAction::Finish,
            id: "t1".into(),
            note: Some("Updated the guide --skip-checks x".into()),
            skip_checks: Some("docs".into()),
            fields: Vec::new(),
        }))
    );
    // Only a finish takes the flag.
    parse_command(&words("task fail --skip-checks docs")).unwrap_err();
}

#[test]
fn delegate_and_spawn_declare_results_and_finish_carries_fields() {
    let verdict = crate::commands::ResultSpec {
        name: "verdict".into(),
        kind: "choice".into(),
        choices: vec!["approve".into(), "changes".into()],
    };
    let notes = crate::commands::ResultSpec {
        name: "notes".into(),
        kind: "text".into(),
        choices: Vec::new(),
    };
    assert_eq!(
        parse_command(&words(
            "task delegate --result verdict=approve|changes --result notes=text bob review it --result x=int"
        )),
        Ok(Command::Remote(RemoteCommand::Delegate {
            card: None,
            to: "bob".into(),
            body: "review it --result x=int".into(),
            result: vec![verdict, notes.clone()],
        }))
    );
    match parse_command(&words(
        "worker spawn --project repo --template codex --result notes=text review it",
    )) {
        Ok(Command::Remote(RemoteCommand::Spawn(args))) => {
            assert_eq!(args.result, vec![notes]);
            assert_eq!(args.body, "review it");
        }
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(
        parse_command(&words(
            "task finish --id t1 --field verdict=changes --field notes=a=b Done"
        )),
        Ok(Command::Remote(RemoteCommand::Update {
            action: UpdateAction::Finish,
            id: "t1".into(),
            note: Some("Done".into()),
            skip_checks: None,
            fields: vec![
                ("verdict".into(), "changes".into()),
                ("notes".into(), "a=b".into())
            ],
        }))
    );
    parse_command(&words("task delegate --result verdict bob x")).unwrap_err();
    parse_command(&words("task finish --field =x")).unwrap_err();
    // Only a finish takes fields.
    parse_command(&words("task fail --field a=b")).unwrap_err();
}

#[test]
fn linked_spawn_sends_only_open_card_work_and_links_the_resolved_checkout() {
    let (endpoint, server) = http_fixture::serve_sequence(vec![
        (
            "200 OK",
            r#"{"can_write":true,"boards":[{"id":"project","columns":[{"cards":[{
            "id":"card-1","key":"SW-42","title":"Test","description":"Details",
            "comments":[{"text":"ignored comment"}],
            "checklist":[{"text":"remaining"},{"text":"already done","done":true}]
        }]}]}]}"#
                .into(),
        ),
        (
            "200 OK",
            r#"{"task":{"id":"created"},"worker":{"worktree":"tree-id"}}"#.into(),
        ),
        ("200 OK", "{}".into()),
        ("200 OK", "{}".into()),
    ]);
    let Command::Remote(cmd) = parse_command(&words(
        "worker spawn --project repo --template agent --worktree feature --card sw-42 review",
    ))
    .unwrap() else {
        panic!()
    };
    cmd.run(&endpoint, "agent", true).unwrap();
    let requests = server.join().unwrap().unwrap();
    assert!(requests.contains(r#""body":"review""#), "{requests}");
    assert!(
        requests.contains(r#""card_text":"SW-42  Test\nDetails\n- [ ] remaining""#),
        "{requests}"
    );
    assert!(!requests.contains("ignored comment") && !requests.contains("already done"));
    assert_eq!(requests.matches("POST /api/boards ").count(), 2);
    assert!(requests.contains(r#""text":"created""#));
    assert!(requests.contains(r#""text":"tree-id""#));
}

#[test]
fn worker_prompt_reads_the_launch_snapshot_without_hook_stdin() {
    let parsed = crate::cli::parse(words("worker-prompt"), Some("launch")).unwrap();
    let Command::Remote(command) = parsed.command else {
        panic!("expected remote command")
    };
    let (endpoint, server) = serve("200 OK", r#"{"prompt":"task\ncard\nproject"}"#);
    command.run(&endpoint, "worker", false).unwrap();
    let request = server.join().unwrap().unwrap();
    assert!(request.contains(r#""task":"launch""#));
    assert!(request.contains(r#""event":"WorkerPrompt""#));
}
