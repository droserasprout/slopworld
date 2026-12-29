use super::*;

#[test]
fn command_schema_is_consistent() {
    Cli::command().debug_assert();
}

#[test]
fn short_help_is_concise_and_long_help_explains_connections() {
    let help = |flag: &str| {
        let Command::Help { usage } = parse(vec![flag.into()], None).unwrap().command else {
            panic!("expected help")
        };
        usage.to_string()
    };
    let short = help("-h");
    let long = help("--help");
    for heading in ["Connection:", "Output:"] {
        assert!(short.contains(heading));
        assert!(long.contains(heading));
    }
    assert!(!short.contains("Connection precedence:"));
    assert!(long.contains("Connection precedence:"));
}

#[test]
fn task_text_keeps_global_options_and_help_literal() {
    for globals in ["", "--json --sidecar --endpoint tank"] {
        for (prefix, update) in [
            ("worker spawn --project p --template t", false),
            ("task delegate agent", false),
            ("task finish --id task-7", true),
        ] {
            for body in [
                "fix --json --endpoint ../invalid --sidecar --help --id other",
                "-- --json --endpoint=../invalid --sidecar --help",
                "help with --endpoint",
            ] {
                let args = format!("{globals} {prefix} {body}")
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect();
                let parsed = parse(args, None).unwrap();
                assert_eq!(parsed.json, !globals.is_empty());
                assert_eq!(
                    parsed.endpoint.as_deref(),
                    (!globals.is_empty()).then_some("tank")
                );
                assert_eq!(
                    parsed.mode,
                    if globals.is_empty() {
                        Mode::Native
                    } else {
                        Mode::Sidecar
                    }
                );
                let expected = body.strip_prefix("-- ").unwrap_or(body);
                match parsed.command {
                    Command::Remote(RemoteCommand::Spawn(args)) => assert_eq!(args.body, expected),
                    Command::Remote(RemoteCommand::Delegate { body, .. }) => {
                        assert_eq!(body, expected)
                    }
                    Command::Remote(RemoteCommand::Update { id, note, .. }) if update => {
                        assert_eq!(id, TaskRef::Id("task-7".into()));
                        assert_eq!(note.as_deref(), Some(expected));
                    }
                    other => panic!("unexpected command: {other:?}"),
                }
            }
        }
    }
}

#[test]
fn task_update_positionals_are_always_notes() {
    for verb in ["accept", "progress", "finish", "fail"] {
        let args = format!("task {verb} task-7 completed")
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let Command::Remote(RemoteCommand::Update { id, note, .. }) =
            parse_command_with_task_id(&args, Some("injected")).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            id,
            TaskRef::Current {
                launch: Some("injected".into())
            }
        );
        assert_eq!(note.as_deref(), Some("task-7 completed"));

        for injected in [None, Some("injected")] {
            let args = format!("task {verb} --id explicit completed")
                .split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>();
            let Command::Remote(RemoteCommand::Update { id, note, .. }) =
                parse_command_with_task_id(&args, injected).unwrap()
            else {
                panic!()
            };
            assert_eq!(id, TaskRef::Id("explicit".into()));
            assert_eq!(note.as_deref(), Some("completed"));
        }
    }
}

#[test]
fn removed_worker_and_log_options_are_rejected() {
    for option in [
        "--durable",
        "--new-worktree",
        "--base HEAD",
        "--worktree-name feature",
    ] {
        let args = format!("worker spawn --project p --template t {option} task")
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        assert!(parse(args, None).is_err(), "{option}");
    }
    for option in ["--daemon", "--all"] {
        assert!(
            parse(vec!["logs".into(), option.into()], None).is_err(),
            "{option}"
        );
    }
}

#[test]
fn endpoint_options_validate_names_and_missing_or_duplicate_values() {
    for input in [
        "--endpoint status",
        "--endpoint= status",
        "--endpoint ../tank status",
        "--endpoint /tank status",
        "--endpoint tank.toml status",
        "--endpoint tank --endpoint other status",
    ] {
        assert!(
            parse(input.split_whitespace().map(str::to_owned).collect(), None).is_err(),
            "{input}"
        );
    }
}

#[test]
fn help_works_before_task_text_with_global_options() {
    for input in [
        "--json worker spawn --help",
        "worker spawn --sidecar --help",
        "task delegate agent --help",
        "task finish --endpoint tank --help",
        "config set --help",
    ] {
        let parsed = parse(input.split_whitespace().map(str::to_owned).collect(), None).unwrap();
        assert!(matches!(parsed.command, Command::Help { .. }), "{input}");
    }
}

#[test]
fn injected_project_defaults_all_project_options_and_explicit_flags_win() {
    for input in [
        "worker spawn --template review",
        "agent create reviewer --template review",
        "template list",
        "template show review",
        "worktree list",
        "worktree create --name review",
        "worktree rename tree --name review",
        "worktree remove tree",
    ] {
        let suffix = if input.starts_with("worker") {
            " inspect --project literal"
        } else {
            ""
        };
        let parse_project = |flags: &str, project| {
            parse_with_project(
                format!("{input}{flags}{suffix}")
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect(),
                None,
                project,
            )
            .map(|parsed| parsed.command)
            .map_err(|error| error.to_string())
        };
        assert_eq!(
            parse_project("", Some("my-repo")).unwrap(),
            parse_project(" --project=my-repo", None).unwrap(),
            "{input}"
        );
        assert_eq!(
            parse_project(" --project=explicit", Some("injected")).unwrap(),
            parse_project(" --project=explicit", None).unwrap(),
            "{input}"
        );
        assert_eq!(parse_project("", Some("")), parse_project("", None));
        parse_project(" --project --", Some("injected")).unwrap_err();
        if !input.starts_with("template") {
            assert!(parse_project("", None).is_err(), "{input}");
            parse_project(" --project=", Some("injected")).unwrap_err();
        }
    }
}

#[test]
fn injected_project_preserves_spaces() {
    let parsed = parse_with_project(
        vec!["worktree".into(), "list".into()],
        None,
        Some("my project"),
    )
    .unwrap();
    assert_eq!(
        parsed.command,
        Command::Remote(RemoteCommand::Worktree(WorktreeArgs::List {
            project: "my project".into(),
        }))
    );
}

#[test]
fn commands_reject_a_sidecar_or_endpoint_selection_they_would_ignore() {
    let args = |input: &str| input.split_whitespace().map(str::to_owned).collect();
    for input in ["--endpoint tank logs", "--endpoint tank paths config"] {
        let error = parse(args(input), None).err().unwrap().to_string();
        assert!(error.contains("this command is local"), "{input}: {error}");
    }
    for input in [
        "--endpoint tank completions bash",
        "--sidecar completions bash",
    ] {
        let error = parse(args(input), None).err().unwrap().to_string();
        assert!(
            error.contains("completions uses neither"),
            "{input}: {error}"
        );
    }
    for input in [
        "--endpoint tank paths endpoint",
        "--endpoint tank status",
        "--sidecar status",
        "--sidecar logs",
        "--sidecar paths config",
        "--sidecar endpoint list",
        "completions bash",
    ] {
        parse(args(input), None).unwrap();
    }
}

#[test]
fn followup_requires_a_message() {
    let args = |input: &str| input.split_whitespace().map(str::to_owned).collect();
    let error = parse(args("task followup --id t1"), None)
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("needs a message"), "{error}");
    parse(args("task followup --id t1 check the tests"), None).unwrap();
}

/// Help with a bare `<CARD>` leaves agents guessing what it takes.
#[test]
fn the_commands_agents_use_describe_every_argument() {
    fn undescribed(command: &clap::Command, path: &str, found: &mut Vec<String>) {
        for arg in command.get_arguments() {
            if arg.get_help().is_none() && !arg.is_hide_set() {
                found.push(format!("{path} {}", arg.get_id()));
            }
        }
        for next in command.get_subcommands() {
            undescribed(next, &format!("{path} {}", next.get_name()), found);
        }
    }
    let cli = Cli::command();
    let mut found = Vec::new();
    for name in [
        "board", "check", "decision", "task", "template", "worker", "worktree",
    ] {
        undescribed(cli.find_subcommand(name).unwrap(), name, &mut found);
    }
    assert_eq!(found, Vec::<String>::new());
}
