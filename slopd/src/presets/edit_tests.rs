use super::*;

fn sandbox() -> PresetDefinition {
    PresetDefinition::Sandbox(Box::new(SandboxPreset {
        name: "dependency".into(),
        ..Default::default()
    }))
}

fn command() -> PresetDefinition {
    PresetDefinition::Command(Box::new(CommandPreset {
        name: "dependent".into(),
        cmd: "true".into(),
        sandbox: vec!["dependency".into()],
        ..Default::default()
    }))
}

#[test]
fn mutations_validate_committed_files_without_waiting_for_catalog_reload() {
    let Some(_) = crate::test_support::isolated_with_env(|command, root| {
        command.env("SLOPD_CONFIG_ROOT", root.join("presets"));
    }) else {
        return;
    };
    assert!(!table().contains(PresetKind::SandboxPresets, "dependency"));
    validate_and_save(&sandbox()).unwrap();
    validate_and_save(&command()).unwrap();
    assert!(matches!(
        delete_user(
            PresetKind::SandboxPresets,
            "dependency",
            &Default::default()
        ),
        Err(PresetError::Invalid(_))
    ));
    delete_user(PresetKind::AppPresets, "dependent", &Default::default()).unwrap();
    delete_user(
        PresetKind::SandboxPresets,
        "dependency",
        &Default::default(),
    )
    .unwrap();
    assert!(matches!(
        validate_and_save(&command()),
        Err(PresetError::Invalid(_))
    ));
}

#[test]
fn concurrent_delete_and_dependency_creation_cannot_commit_an_unresolved_reference() {
    let Some(_) = crate::test_support::isolated_with_env(|command, root| {
        command.env("SLOPD_CONFIG_ROOT", root.join("presets"));
    }) else {
        return;
    };
    validate_and_save(&sandbox()).unwrap();
    let guard = mutation_guard().unwrap();
    let start = Arc::new(std::sync::Barrier::new(3));
    let delete_start = start.clone();
    let delete = std::thread::spawn(move || {
        delete_start.wait();
        delete_user(
            PresetKind::SandboxPresets,
            "dependency",
            &Default::default(),
        )
    });
    let save_start = start.clone();
    let save = std::thread::spawn(move || {
        save_start.wait();
        validate_and_save(&command())
    });
    start.wait();
    drop(guard);
    let deleted = delete.join().unwrap().is_ok();
    let saved = save.join().unwrap().is_ok();
    assert_ne!(deleted, saved);
    let current = Table::try_load_from(&Table::dir()).unwrap();
    if saved {
        assert!(current.contains(PresetKind::SandboxPresets, "dependency"));
        assert!(current.contains(PresetKind::AppPresets, "dependent"));
    } else {
        assert!(!current.contains(PresetKind::SandboxPresets, "dependency"));
        assert!(!current.contains(PresetKind::AppPresets, "dependent"));
    }
}

#[test]
fn deleting_a_preset_named_by_the_config_is_refused_unless_a_builtin_replaces_it() {
    let builtins = Table::builtins();
    let mut cfg = crate::config::Config::default();
    cfg.defaults.agent = "mine".into();
    let error = check_config_references(PresetKind::AppPresets, "mine", &builtins, &cfg)
        .unwrap_err()
        .to_string();
    assert!(error.contains("default agent"), "{error}");

    cfg.defaults.agent = "claude".into();
    let mut agent = crate::config::SessionCfg::named("worker");
    agent.command = "mine".into();
    agent.sandbox = vec!["my-sandbox".into()];
    cfg.sessions.push(agent);
    assert!(check_config_references(PresetKind::AppPresets, "mine", &builtins, &cfg).is_err());
    assert!(
        check_config_references(PresetKind::SandboxPresets, "my-sandbox", &builtins, &cfg).is_err()
    );

    // A user copy of a built-in can go: the built-in still resolves the name.
    let builtin = builtins.commands[0].name.clone();
    cfg.defaults.agent.clone_from(&builtin);
    check_config_references(PresetKind::AppPresets, &builtin, &builtins, &cfg).unwrap();

    cfg.sessions.clear();
    check_config_references(PresetKind::AppPresets, "mine", &builtins, &cfg).unwrap();
}

#[cfg(unix)]
#[test]
fn saved_presets_and_their_new_directories_are_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("config");
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    save_definition_in(&root, &sandbox()).unwrap();
    save_definition_in(&root, &command()).unwrap();
    for (kind, name) in [
        ("sandbox_presets", "dependency"),
        ("app_presets", "dependent"),
    ] {
        assert_eq!(mode(&root.join(kind)), 0o700, "{kind}");
        assert_eq!(
            mode(&root.join(kind).join(format!("{name}.toml"))),
            0o600,
            "{name}"
        );
    }
    assert_eq!(mode(&root), 0o700);
}
