use super::*;
use crate::desktop::Environment;

#[test]
fn invalid_preset_message_retains_the_path_failure() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    let alias = root.join("runtime-alias");
    std::os::unix::fs::symlink(&alias, &alias).unwrap();
    let preset = SandboxPreset {
        name: "runtime".into(),
        ro: vec![alias.join("game").to_string_lossy().into_owned()],
        ..Default::default()
    };
    let session = SessionCfg {
        name: "agent".into(),
        sandbox: vec![preset.name.clone()],
        ..Default::default()
    };
    let table = crate::test_support::table_with([preset]);
    let project = ProjectCfg::named("project");
    let error = presets_for(&Config::default(), &session, &project, &table)
        .unwrap_err()
        .to_string();
    for detail in [
        "agent",
        "project",
        "runtime",
        "runtime-alias",
        "unresolved safety path",
    ] {
        assert!(error.contains(detail), "{error}");
    }
    std::fs::remove_file(&alias).unwrap();
    std::os::unix::fs::symlink(root.join("missing-runtime"), &alias).unwrap();
    presets_for(&Config::default(), &session, &project, &table).unwrap();
}

/// A host errand runs without bwrap. Its argument list ends with the shell command.
#[test]
fn a_host_errand_is_not_sandboxed() {
    let cfg = Config::default();
    let s = SessionCfg {
        name: "a".into(),
        project: "p".into(),
        command: "bash".into(),
        sandbox: vec!["x11".into()],
        ..Default::default()
    };
    let p = ProjectCfg::at("p", "/tmp");
    let a = host_argv(&cfg, &s, &p).unwrap();

    assert_eq!(a[0], "env");
    assert!(!a.iter().any(|x| x == "bwrap" || x == "--clearenv"));
    assert!(a.contains(&format!("TERM={PANE_TERM}")));
    assert!(a.contains(&format!("LESSUTFCHARDEF={}", pane_less_utfchardef())));
    assert!(a.contains(&"SLOPWORLD_PROJECT=p".to_string()));
    // The selected shell command is last in the argument list.
    let want = shell_split(&host_command(&cfg, &s, host_shell().as_deref())).unwrap();
    assert_eq!(a[a.len() - want.len()..], want[..]);
}

/// Sandbox errands use `[defaults] shell`. Host errands use `$SHELL` when available.
/// An explicit errand command overrides either default.
#[test]
fn a_host_errand_opens_the_login_shell_unless_it_named_one() {
    let cfg = Config::default();
    let bare = SessionCfg {
        command: cfg.defaults.shell.clone(),
        ..Default::default()
    };
    assert_eq!(
        host_command(&cfg, &bare, Some("/usr/bin/zsh")),
        "/usr/bin/zsh"
    );
    // Use the configured command when no host shell is available.
    assert_eq!(host_command(&cfg, &bare, None), cfg.command_of(&bare));

    // Preserve explicit command presets and custom command lines.
    let named = SessionCfg {
        command: "zsh".into(),
        ..Default::default()
    };
    assert_eq!(
        host_command(&cfg, &named, Some("/bin/bash")),
        cfg.command_of(&named)
    );
    let own = SessionCfg {
        command: cfg.defaults.shell.clone(),
        cmd: Some("htop".into()),
        ..Default::default()
    };
    assert_eq!(host_command(&cfg, &own, Some("/bin/bash")), "htop");
}

#[test]
fn foreground_shell_commands_mean_an_idle_host_prompt() {
    assert!(is_shell_command("/bin/bash"));
    assert!(is_shell_command("-zsh"));
    assert!(is_shell_command("fish"));
    assert!(!is_shell_command("python"));
    assert!(!is_shell_command("codex"));
}

/// The session name includes the project name followed by the shell name.
/// Different projects therefore use different terminal names.
#[test]
fn a_host_errand_is_named_for_its_project_and_its_shell() {
    assert_eq!(
        session_name_for("slopworld", Some("/usr/bin/zsh")),
        "slopworld-zsh"
    );
    assert_eq!(session_name_for("tmp", Some("/bin/bash")), "tmp-bash");
    assert_eq!(session_name_for("tmp", Some("fish")), "tmp-fish");
    assert!(!host_session_name("my.project").contains('.'));
    // Missing shell and project values use their respective fallback names.
    assert_eq!(session_name_for("tmp", None), "tmp-shell");
    assert_eq!(session_name_for("", Some("/usr/bin/zsh")), "zsh");
}
/// Each session has a separate private copy that preserves the source directory structure.
/// Paths with the same basename use different destinations.
#[test]
fn a_private_path_is_per_session_and_keeps_its_shape() {
    let a = private_path("one", "/home/u/.config/opencode").unwrap();
    let b = private_path("one", "/home/u/.local/share/opencode").unwrap();
    assert_ne!(a, b);

    assert_ne!(
        private_path("one", "/etc/x").unwrap(),
        private_path("two", "/etc/x").unwrap()
    );
    assert!(
        private_path("one", "/etc/x")
            .unwrap()
            .starts_with(state_root().join("one"))
    );

    // Use the path relative to home for sources under home.
    // For other sources, preserve the path from the filesystem root.
    if let Some(home) = dirs::home_dir() {
        let mine = private_path("one", &home.join(".claude").to_string_lossy()).unwrap();
        assert_eq!(mine, state_root().join("one/home/.claude"));
    }
    assert_eq!(
        private_path("one", "/etc/x").unwrap(),
        state_root().join("one/root/etc/x")
    );
}

#[test]
fn private_state_paths_reject_traversal_and_absolute_identities() {
    for state_id in ["../escape", "one/two", "/tmp/escape", ".", ".trash"] {
        let s = SessionCfg::named("bad-state").with_state_id(state_id);
        assert!(state_dir(&s).is_err(), "accepted state id {state_id:?}");
        assert!(
            private_path(state_id, "/etc/tool").is_err(),
            "accepted private path state id {state_id:?}"
        );
    }
}

#[test]
fn state_directory_follows_the_identity_not_the_agent_name() {
    let before = SessionCfg::named("before").with_state_id("stable-agent-state");
    let after = SessionCfg {
        name: "after".into(),
        ..before.clone()
    };

    assert_eq!(state_dir(&before).unwrap(), state_dir(&after).unwrap());
    assert_eq!(
        state_dir(&before).unwrap(),
        state_root().join("stable-agent-state")
    );
}

#[test]
fn persistent_tmp_is_created_under_the_agent_state() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let state_id = format!("persistent-tmp-{}", uuid::Uuid::new_v4());
    let s = SessionCfg {
        name: "tmp-agent".into(),
        state_id,
        persistent_tmp: true,
        ..Default::default()
    };
    let p = ProjectCfg::at("p", "/tmp");

    crate::test_support::default_profiles(&crate::presets::table());
    crate::sandbox::network::prepare(
        &Config::default(),
        &s,
        &p,
        &crate::sandbox::presets_for(&Config::default(), &s, &p, &crate::presets::table()).unwrap(),
        &crate::desktop::Environment::inherited(),
    )
    .expect("persistent tmp preparation");
    assert!(persistent_tmp_path(&s).unwrap().is_dir());
    std::fs::remove_dir_all(state_dir(&s).unwrap()).unwrap();
}

#[test]
fn a_missing_private_source_still_gets_its_own_copy_on_first_launch() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    // A first-run agent: its transcript directory does not exist on the host yet. It must
    // be private from this launch on, not only once some other process creates it.
    // Outside /tmp: the old rule only made fresh copies for tmpfs paths. The host path
    // is never created, so it need not be writable.
    let root = std::path::PathBuf::from(format!("/nonexistent-slopd-{}", uuid::Uuid::new_v4()));
    let host = root.join("projects");
    let state_id = uuid::Uuid::new_v4().to_string();
    let s = SessionCfg {
        name: "first-run".into(),
        state_id: state_id.clone(),
        project: "p".into(),
        sandbox: vec!["transcripts".into()],
        ..Default::default()
    };
    let table = crate::test_support::table_with([SandboxPreset {
        name: "transcripts".into(),
        private: vec![host.to_string_lossy().into_owned()],
        ..Default::default()
    }]);
    let p = ProjectCfg::at("p", "/tmp");
    let cfg = Config::default();
    crate::test_support::default_profiles(&table);
    let presets = crate::sandbox::presets_for(&cfg, &s, &p, &table).unwrap();
    crate::sandbox::network::prepare(
        &cfg,
        &s,
        &p,
        &presets,
        &crate::desktop::Environment::inherited(),
    )
    .expect("preparation");

    let copy = private_path(&state_id, host.to_string_lossy().as_ref()).unwrap();
    assert!(copy.is_dir(), "no private copy for a missing source");
    assert!(!host.exists(), "preparation must not create the host path");
    let argv = build_argv_in(&cfg, &s, &p, &table).unwrap();
    let mounted = argv.windows(3).any(|w| {
        w[0] == "--bind" && w[1] == copy.to_string_lossy() && w[2] == host.to_string_lossy()
    });
    assert!(mounted, "private copy is not mounted: {argv:?}");

    assert!(!root.exists());
    std::fs::remove_dir_all(state_dir(&s).unwrap()).unwrap();
}

#[test]
fn stored_state_keys_cannot_escape_or_name_the_trash_root() {
    let root = Path::new("/tmp/state-root");
    assert_eq!(direct_child(root, "one").unwrap(), root.join("one"));
    for key in ["", ".", "..", "../one", "one/two", "/tmp/one", ".trash"] {
        assert!(direct_child(root, key).is_err(), "accepted {key:?}");
    }
}

#[test]
fn agent_shell_presets_resolve_to_absolute_executables() {
    let mut cfg = Config::default();
    for name in ["bash", "sh"] {
        cfg.defaults.agent_shell = name.into();
        let path = agent_shell_path(&cfg).expect("installed shell preset");
        assert!(
            Path::new(&path).is_absolute(),
            "{name} resolved to {path:?}"
        );
        assert_eq!(Path::new(&path).file_name().unwrap(), name);
    }
}

#[test]
fn an_agent_shell_choice_can_resolve_outside_path() {
    let path = "/opt/custom shells/my-shell";
    let resolved = resolve_agent_shell("my-shell", &Table::builtins(), |name| {
        assert_eq!(name, "my-shell");
        Some(path.to_owned())
    })
    .unwrap();
    assert_eq!(resolved, path);
}

/// Tests inspect the generated argument list. Production startup saves and executes the same launch plan.
pub(crate) fn build_argv(cfg: &Config, s: &SessionCfg, p: &ProjectCfg) -> Result<Vec<String>> {
    build_argv_in(cfg, s, p, &crate::presets::table())
}

/// [`build_argv`] against a test catalog.
pub(crate) fn build_argv_in(
    cfg: &Config,
    s: &SessionCfg,
    p: &ProjectCfg,
    table: &crate::presets::Table,
) -> Result<Vec<String>> {
    build_plan(
        cfg,
        s,
        p,
        &crate::sandbox::presets_for(cfg, s, p, table)?,
        &crate::worktrees::Store::default(),
        &Environment::inherited(),
    )
    .map(|plan| plan.lower_resolved())
}

#[test]
fn nested_private_roots_fail_before_preparation_in_either_order() {
    // Concurrent storage creation can change protected paths between safety lookups.
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let root = std::env::temp_dir().join(format!("slopd-nested-private-{}", uuid::Uuid::new_v4()));
    let host = root.join("host");
    std::fs::create_dir_all(host.join("child")).unwrap();
    std::fs::write(host.join("auth"), "credential").unwrap();
    let project = ProjectCfg::at("p", root.to_string_lossy().into_owned());
    for reverse in [false, true] {
        for separate_presets in [false, true] {
            let mut roots = vec![
                host.to_string_lossy().into_owned(),
                host.join("child").to_string_lossy().into_owned(),
            ];
            if reverse {
                roots.reverse();
            }
            let mut presets = vec![SandboxPreset {
                name: "parent".into(),
                private: roots,
                ..Default::default()
            }];
            if separate_presets {
                let child = presets[0].private.pop().unwrap();
                presets.push(SandboxPreset {
                    name: "child".into(),
                    private: vec![child],
                    ..Default::default()
                });
            }
            let session = SessionCfg {
                name: "nested".into(),
                // Keep host agent configuration out of the overlap check.
                command: "bash".into(),
                state_id: uuid::Uuid::new_v4().to_string(),
                sandbox: presets.iter().map(|preset| preset.name.clone()).collect(),
                ..Default::default()
            };
            let table = crate::test_support::table_with(presets);
            let error = presets_for(&Config::default(), &session, &project, &table).unwrap_err();
            assert!(format!("{error:#}").contains("overlap"), "{error:#}");
            assert!(!state_dir(&session).unwrap().exists());
        }
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_check_sandbox_has_no_credential_no_network_and_read_only_git_metadata() {
    let root = crate::worktrees::tests::repo();
    let tree = root.with_extension("trees").join("feature");
    std::fs::create_dir_all(tree.parent().unwrap()).unwrap();
    crate::test_support::run_git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feature",
            tree.to_str().unwrap(),
        ],
    );
    let common = root.join(".git").canonicalize().unwrap();
    let project = ProjectCfg {
        worktree_repository: Some(common.clone()),
        ..ProjectCfg::at("repo", tree.to_string_lossy().into_owned())
    };
    let mut cfg = Config::default();
    cfg.daemon.token = "root-secret".into();
    let table = crate::presets::table();
    for network in [false, true] {
        let session = check_session(&project, "checks-test", "just check", network);
        let presets = presets_for(&cfg, &session, &project, &table).unwrap();
        let plan = build_check_plan(
            &cfg,
            &session,
            &project,
            &presets,
            &crate::worktrees::Store::default(),
            &Environment::inherited(),
        )
        .unwrap();
        let argv = plan.lower_resolved();
        assert!(
            !argv
                .iter()
                .any(|arg| arg.contains("SLOPD_TOKEN") || arg.contains("root-secret"))
        );
        assert!(!argv.iter().any(|arg| arg == "SLOPD_URL"));
        assert_eq!(argv.iter().any(|arg| arg == "--share-net"), network);
        assert_eq!(argv.iter().any(|arg| arg == "pasta"), network);
        assert!(argv.ends_with(&["/bin/sh".into(), "-c".into(), "just check".into()]));
        let tree_path = tree.to_string_lossy().into_owned();
        assert!(
            argv.windows(3)
                .any(|w| w[0] == "--bind" && w[1] == tree_path && w[2] == tree_path),
            "the worktree is writable"
        );
        let common = common.to_string_lossy().into_owned();
        assert!(
            argv.windows(2)
                .any(|w| w[0] == "--ro-bind" && w[1] == common),
            "the Git common dir is read-only: {argv:?}"
        );
        assert!(
            !argv.windows(2).any(|w| w[0] == "--bind" && w[1] == common),
            "{argv:?}"
        );
    }
}
