use super::*;

#[test]
fn lowering_preserves_wrappers_and_section_order() {
    let plan = LaunchPlan {
        secrets: None,
        session: "a".into(),
        limits: vec!["systemd-run".into(), "--".into()],
        pasta: vec!["pasta".into(), "--".into()],
        bwrap: vec!["bwrap".into(), "--clearenv".into()],
        cwd: "/".into(),
        environment: vec!["--setenv".into(), "EMPTY".into(), String::new()],
        mounts: vec!["--bind".into(), "/host".into(), "/guest".into()],
        command: vec!["agent".into(), "two words".into()],
        known_secrets: vec!["worker-secret".into()],
    };
    assert_eq!(
        plan.lower(),
        vec![
            "systemd-run",
            "--",
            "pasta",
            "--",
            "bwrap",
            "--clearenv",
            "--bind",
            "/host",
            "/guest",
            "--setenv",
            "EMPTY",
            "",
            "--",
            "agent",
            "two words"
        ]
    );
}

#[test]
fn log_line_is_one_redacted_line() {
    let plan = LaunchPlan {
        secrets: None,
        session: "a".into(),
        limits: Vec::new(),
        pasta: Vec::new(),
        bwrap: vec!["bwrap".into()],
        cwd: "/".into(),
        environment: vec![
            "--setenv".into(),
            "SLOPD_TOKEN".into(),
            "worker-secret".into(),
        ],
        mounts: vec!["--bind".into(), "/host\nnext".into(), "/guest dir".into()],
        command: vec!["agent".into()],
        known_secrets: vec!["worker-secret".into()],
    };
    let line = plan.render_line();
    assert!(!line.contains('\n'), "{line}");
    assert!(!line.contains("worker-secret"), "{line}");
    assert!(
        line.starts_with("bwrap --bind '/host\\nnext' '/guest dir' --setenv"),
        "{line}"
    );
}

#[test]
fn environment_and_sensitive_command_values_are_redacted_structurally() {
    let plan = LaunchPlan {
        secrets: None,
        session: "a".into(),
        limits: Vec::new(),
        pasta: Vec::new(),
        bwrap: Vec::new(),
        cwd: "/".into(),
        environment: vec![
            "--setenv".into(),
            "SLOPD_TOKEN".into(),
            "worker-secret".into(),
            "PATH=/secret/path".into(),
        ],
        mounts: Vec::new(),
        command: vec![
            "agent".into(),
            "--api-key".into(),
            "worker-secret".into(),
            "--model=opus".into(),
            "unknown positional".into(),
        ],
        known_secrets: vec!["worker-secret".into()],
    };
    let view = plan.view();
    assert_eq!(view.environment[2], REDACTED);
    assert_eq!(view.environment[3], "PATH=<redacted>");
    assert_eq!(view.command[1], "--api-key");
    assert_eq!(view.command[2], REDACTED);
    assert_eq!(view.command[3], UNKNOWN_ARG);
    assert_eq!(view.command[4], UNKNOWN_ARG);
    assert!(
        !serde_json::to_string(&view)
            .unwrap()
            .contains("worker-secret")
    );
}

#[test]
fn restart_redaction_does_not_need_the_original_secret() {
    let view = PlanView {
        version: 1,
        session: "worker".into(),
        limits: Vec::new(),
        pasta: Vec::new(),
        bwrap: Vec::new(),
        environment: vec!["--setenv".into(), "SLOPD_TOKEN".into(), "old-secret".into()],
        mounts: Vec::new(),
        command: vec!["agent".into(), "--token=old-secret".into()],
        argv: Vec::new(),
        launcher: Vec::new(),
        descriptor: Vec::new(),
    };
    let safe = sanitize_view(&view);
    let text = serde_json::to_string(&safe).unwrap();
    assert!(!text.contains("old-secret"));
    assert!(text.contains(REDACTED));
}

#[test]
fn live_process_and_tmux_diagnostics_use_the_same_safe_boundary() {
    let process = sanitize_process_argv(&[
        "agent".into(),
        "--worker-token".into(),
        "worker-secret".into(),
        "SLOPD_TOKEN=worker-secret".into(),
        "--model=opus".into(),
    ]);
    assert!(process.iter().all(|arg| arg == UNKNOWN_ARG));
    let hostile = sanitize_process_argv(&[
        "descendant-secret".into(),
        "https://user:secret@host/?q=value".into(),
        "SECRET=value".into(),
        "--secret-token=value".into(),
        "--help".into(),
    ]);
    assert_eq!(
        hostile,
        [UNKNOWN_ARG, UNKNOWN_ARG, UNKNOWN_ARG, UNKNOWN_ARG, "--help"]
    );
    assert_eq!(
        sanitize_diagnostic("tmux: worker-secret appeared in the command"),
        "details omitted by launch redaction policy"
    );
}

#[test]
fn unknown_assignments_do_not_preserve_url_credentials() {
    let args = vec![
        "agent".into(),
        "https://user:secret@host/?q=value".into(),
        "https://user:secret@host/?token=value".into(),
    ];
    let safe = sanitize_command(&args, &[]);
    assert_eq!(safe, ["agent", UNKNOWN_ARG, UNKNOWN_ARG]);
}

#[test]
fn shell_quote_keeps_argument_boundaries_for_special_values() {
    assert_eq!(shell_quote(""), "''");
    assert_eq!(shell_quote("a b"), "'a b'");
    assert_eq!(shell_quote("a'b"), "'a'\\''b'");
}

#[tokio::test]
async fn saved_projection_is_private_and_replaces_atomically() {
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!(
        "slopd-launch-plan-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("launch-plan.json");
    let plan = LaunchPlan {
        secrets: None,
        session: "worker".into(),
        limits: Vec::new(),
        pasta: Vec::new(),
        bwrap: Vec::new(),
        cwd: "/".into(),
        environment: vec![
            "--setenv".into(),
            "SLOPD_TOKEN".into(),
            "worker-secret".into(),
        ],
        mounts: Vec::new(),
        command: vec!["agent".into(), "--token".into(), "worker-secret".into()],
        known_secrets: vec!["worker-secret".into()],
    };

    plan.save_at(&path).await.unwrap();
    let first = std::fs::read_to_string(&path).unwrap();
    assert!(!first.contains("worker-secret"));
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(!dir.join("launch-plan.json.tmp").exists());

    let mut replacement = plan;
    replacement.session = "replacement".into();
    replacement.save_at(&path).await.unwrap();
    assert_eq!(
        serde_json::from_str::<PlanView>(&std::fs::read_to_string(&path).unwrap())
            .unwrap()
            .session,
        "replacement"
    );

    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn overlapping_secrets_are_redacted_independent_of_order() {
    for secrets in [
        vec!["token", "token-long"],
        vec!["token-long", "token"],
        vec!["aba", "bab"],
    ] {
        let secrets = secrets.into_iter().map(str::to_owned).collect::<Vec<_>>();
        let input = if secrets[0] == "aba" {
            "ababa"
        } else {
            "token-long"
        };
        assert_eq!(redact_known(input, &secrets), REDACTED);
    }
}

#[test]
fn known_secrets_in_session_and_assignment_keys_are_redacted() {
    let plan = LaunchPlan {
        secrets: None,
        session: "SECRET-worker".into(),
        limits: vec![],
        pasta: vec![],
        bwrap: vec![],
        cwd: "/".into(),
        mounts: vec![],
        environment: vec!["SECRET_KEY=value".into()],
        command: vec!["SECRET_KEY=value".into(), "SECRET_KEY=value".into()],
        known_secrets: vec!["SECRET".into()],
    };
    let view = plan.view();
    assert_eq!(view.environment, ["<redacted>_KEY=<redacted>"]);
    assert_eq!(
        view.command,
        ["<redacted>_KEY=<redacted>", "<redacted>_KEY=<redacted>"]
    );
    assert!(!serde_json::to_string(&view).unwrap().contains("SECRET"));
}

#[test]
fn saved_plan_shows_paths_and_keeps_values_and_command_arguments_hidden() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let session = SessionCfg::named("configured").with_state_id(uuid::Uuid::new_v4().to_string());
    let dir = super::super::state_dir(&session).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    let scope = format!("--unit=slopworld-{}.scope", uuid::Uuid::new_v4());
    let edited = PlanView {
        version: 1,
        session: "renamed".into(),
        limits: vec![scope.clone()],
        pasta: vec!["--config-net".into()],
        bwrap: vec!["--unshare-all".into()],
        environment: vec!["--setenv".into(), "HOME".into(), "env-value".into()],
        mounts: vec!["--ro-bind".into(), "/usr".into(), "/usr".into()],
        command: vec!["claude".into(), "positional-value".into(), "--help".into()],
        argv: vec!["stale".into()],
        launcher: vec!["sh".into()],
        descriptor: vec![
            "--setenv".into(),
            "SLOPD_TOKEN".into(),
            "descriptor-value".into(),
        ],
    };
    std::fs::write(
        dir.join("launch-plan.json"),
        serde_json::to_string(&edited).unwrap(),
    )
    .unwrap();
    let safe = read_for_inspection(&session).unwrap().unwrap().view;
    assert_eq!(safe.session, "configured");
    assert_eq!(safe.limits, [scope]);
    assert_eq!(safe.mounts, ["--ro-bind", "/usr", "/usr"]);
    assert_eq!(safe.bwrap, ["--unshare-all"]);
    assert_eq!(safe.environment, ["--setenv", "HOME", REDACTED]);
    assert_eq!(safe.descriptor, ["--setenv", "SLOPD_TOKEN", REDACTED]);
    assert_eq!(safe.command, ["claude", UNKNOWN_ARG, "--help"]);
    let text = serde_json::to_string(&safe).unwrap();
    for value in ["env-value", "descriptor-value", "positional-value", "stale"] {
        assert!(!text.contains(value), "{value} leaked");
    }
}

fn worker_plan(dir: &Path) -> LaunchPlan {
    LaunchPlan {
        secrets: Some(LaunchSecrets {
            path: dir.join("launch-args"),
            args: vec![],
            prompt: None,
        }),
        session: "worker".into(),
        limits: vec![],
        pasta: vec![],
        bwrap: vec![],
        mounts: vec![],
        environment: vec![],
        cwd: "/".into(),
        command: vec!["printf".into(), "%s".into()],
        known_secrets: vec![],
    }
}

#[tokio::test]
async fn launcher_appends_literal_multiline_text_after_tmux_and_unlinks_it() {
    let dir = tempfile::tempdir().unwrap();
    for first in ["--help", "/exit", "!exit", "ordinary"] {
        let mut plan = worker_plan(dir.path());
        let text = format!(
            "{first}\n$(exit 1) 'quoted' \"$HOME\"\n{}end",
            "line\n".repeat(15000)
        );
        plan.worker_prompt(text.clone()).unwrap();
        let args = plan.launcher();
        assert!(!plan.render_line().contains("quoted"));
        assert!(!plan.lower().join(" ").contains("quoted"));
        plan.secrets.as_ref().unwrap().write().await.unwrap();
        let out = std::process::Command::new(&args[0])
            .args(&args[1..])
            .args(&plan.command)
            .output()
            .unwrap();
        assert!(out.status.success());
        let prompt = String::from_utf8(out.stdout).unwrap();
        assert!(prompt.ends_with(&text));
        assert!(!prompt.starts_with(['-', '/', '!']));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}

#[tokio::test]
async fn prompt_over_the_argument_limit_is_read_from_a_private_descriptor() {
    let dir = tempfile::tempdir().unwrap();
    let mut plan = worker_plan(dir.path());
    let text = "x".repeat(ARG_LIMIT);
    plan.worker_prompt(text.clone()).unwrap();
    let args = plan.launcher();
    assert!(plan.command.last().unwrap().contains(GUEST_PROMPT));
    assert!(plan.mounts.iter().any(|arg| arg == "--ro-bind-data"));
    plan.secrets.as_ref().unwrap().write().await.unwrap();
    let out = std::process::Command::new(&args[0])
        .args(&args[1..])
        .args(["/bin/sh", "-c", "cat <&4"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(out.stdout, text.as_bytes());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}
