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
        sandbox_snapshots: vec![preset],
        ..Default::default()
    };
    let project = ProjectCfg {
        name: "project".into(),
        ..Default::default()
    };
    let error = presets_for(
        &Config::default(),
        &session,
        &project,
        &session.preset_table(),
    )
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
    presets_for(
        &Config::default(),
        &session,
        &project,
        &session.preset_table(),
    )
    .unwrap();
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
    let p = ProjectCfg {
        name: "p".into(),
        dir: "/tmp".into(),
        ..Default::default()
    };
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
        let s = SessionCfg {
            name: "bad-state".into(),
            state_id: state_id.into(),
            ..Default::default()
        };
        assert!(state_dir(&s).is_err(), "accepted state id {state_id:?}");
        assert!(
            private_path(state_id, "/etc/tool").is_err(),
            "accepted private path state id {state_id:?}"
        );
    }
}

#[test]
fn state_directory_follows_the_identity_not_the_agent_name() {
    let before = SessionCfg {
        name: "before".into(),
        state_id: "stable-agent-state".into(),
        ..Default::default()
    };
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
    let p = ProjectCfg {
        name: "p".into(),
        dir: "/tmp".into(),
        ..Default::default()
    };

    crate::sandbox::network::prepare(
        &Config::default(),
        &s,
        &p,
        &crate::sandbox::presets_for(&Config::default(), &s, &p, &s.preset_table()).unwrap(),
        &crate::desktop::Environment::inherited(),
    )
    .expect("persistent tmp preparation");
    assert!(persistent_tmp_path(&s).unwrap().is_dir());
    std::fs::remove_dir_all(state_dir(&s).unwrap()).unwrap();
}

#[test]
fn preparation_uses_captured_presets_like_the_launch_plan() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let root = std::env::temp_dir().join(format!("slopd-snapshot-prep-{}", uuid::Uuid::new_v4()));
    let host = root.join("private");
    std::fs::create_dir_all(host.join("prompts")).unwrap();
    std::fs::write(host.join("auth.json"), "captured auth").unwrap();
    std::fs::write(host.join("prompts/one.md"), "prompt").unwrap();

    let state_id = uuid::Uuid::new_v4().to_string();
    let s = SessionCfg {
        name: "snapshot-agent".into(),
        state_id: state_id.clone(),
        project: "p".into(),
        sandbox: vec!["codex".into()],
        // This stands in for a pre-change Codex snapshot: it still seeds its private tree,
        // while the live builtin now describes a shared credential file.
        sandbox_snapshots: vec![SandboxPreset {
            name: "codex".into(),
            private: vec![host.to_string_lossy().into_owned()],
            seed: vec![host.join("prompts").to_string_lossy().into_owned()],
            ..Default::default()
        }],
        ..Default::default()
    };
    let p = ProjectCfg {
        name: "p".into(),
        dir: "/tmp".into(),
        ..Default::default()
    };

    let mut cfg = Config::default();
    cfg.defaults.agent = "codex".into();
    crate::sandbox::network::prepare(
        &cfg,
        &s,
        &p,
        &crate::sandbox::presets_for(&cfg, &s, &p, &s.preset_table()).unwrap(),
        &crate::desktop::Environment::inherited(),
    )
    .expect("snapshot preparation");
    let copy = private_path(&state_id, host.to_string_lossy().as_ref()).unwrap();
    assert_eq!(
        std::fs::read_to_string(copy.join("auth.json")).unwrap(),
        "captured auth"
    );
    assert!(copy.join("prompts/one.md").is_file());

    std::fs::remove_dir_all(root).unwrap();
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
        sandbox_snapshots: vec![SandboxPreset {
            name: "transcripts".into(),
            private: vec![host.to_string_lossy().into_owned()],
            ..Default::default()
        }],
        ..Default::default()
    };
    let p = ProjectCfg {
        name: "p".into(),
        dir: "/tmp".into(),
        ..Default::default()
    };
    let cfg = Config::default();
    let table = s.preset_table();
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
    let argv = build_argv(&cfg, &s, &p).unwrap();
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

/// Tests inspect the generated argument list. Production startup saves and executes the same launch plan.
pub(crate) fn build_argv(cfg: &Config, s: &SessionCfg, p: &ProjectCfg) -> Result<Vec<String>> {
    build_plan(
        cfg,
        s,
        p,
        &crate::sandbox::presets_for(cfg, s, p, &s.preset_table())?,
        &Environment::inherited(),
    )
    .map(|plan| plan.lower_resolved())
}

#[tokio::test]
async fn nested_private_roots_fail_before_preparation_in_either_order() {
    // Concurrent storage creation can change protected paths between safety lookups.
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let root = std::env::temp_dir().join(format!("slopd-nested-private-{}", uuid::Uuid::new_v4()));
    let host = root.join("host");
    std::fs::create_dir_all(host.join("child")).unwrap();
    std::fs::write(host.join("auth"), "credential").unwrap();
    let project = ProjectCfg {
        name: "p".into(),
        dir: root.to_string_lossy().into_owned(),
        ..Default::default()
    };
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
                sandbox_snapshots: presets,
                ..Default::default()
            };
            let error = prepare_launch(&Config::default(), &session, &project)
                .await
                .unwrap_err();
            assert!(format!("{error:#}").contains("overlap"), "{error:#}");
            assert!(!state_dir(&session).unwrap().exists());
        }
    }
    std::fs::remove_dir_all(root).unwrap();
}
