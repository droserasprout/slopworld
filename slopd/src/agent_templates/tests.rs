use super::*;
use crate::config::{Config, ProjectCfg};

fn command() -> CommandPreset {
    CommandPreset {
        name: "agent".into(),
        cmd: "agent --safe".into(),
        ..Default::default()
    }
}

fn sandbox() -> SandboxPreset {
    SandboxPreset {
        name: "captured".into(),
        description: "Captured sandbox".into(),
        ..Default::default()
    }
}

fn template() -> AgentTemplate {
    AgentTemplate {
        name: "reviewer".into(),
        version: 0,
        description: "Review changes".into(),
        defaults: AgentTemplateDefaults {
            permissions: Default::default(),
            workers: Default::default(),
            command: Some(command()),
            cmd: None,
            args: None,
            sandbox: vec![],
            sandbox_presets: vec![],
            persistent_tmp: Some(false),
            network: Some(NetworkMode::Private),
            dns: Some(DnsConfig::Resolved),
            limits: Limits::default(),
            autostart: Some(false),
            auto_resume: Some(false),
            initial_prompt: String::new(),
        },
    }
}

#[test]
fn template_instantiation_mints_fresh_session_identity() {
    let template = template();
    let first = template.instantiate("one".into(), "repo".into());
    let second = template.instantiate("two".into(), "repo".into());
    assert_ne!(first.state_id, second.state_id);
    assert_eq!(first.name, "one");
    assert_eq!(first.project, "repo");
    assert!(first.daemon_token.is_none());
}

#[test]
fn sandbox_dependencies_follow_snapshots_instead_of_live_definitions() {
    let cfg = Config::default();
    let project = ProjectCfg::default();
    let mut instance = template().instantiate("agent".into(), "repo".into());
    instance.sandbox = vec!["codex".into()];
    // The live codex preset requires display presets. This captured version instead
    // requires a dependency which exists only in the snapshot, including a nested edge.
    instance.sandbox_snapshots = vec![
        SandboxPreset {
            name: "codex".into(),
            requires: vec!["captured".into()],
            ..Default::default()
        },
        SandboxPreset {
            name: "captured".into(),
            requires: vec!["nested".into()],
            ..Default::default()
        },
        SandboxPreset {
            name: "nested".into(),
            ..Default::default()
        },
    ];
    let resolved = cfg.sandbox_of(&instance, &project);
    let after_global = resolved.iter().position(|name| name == "global").unwrap();
    assert_eq!(
        &resolved[after_global..],
        ["global", "nested", "captured", "codex"]
    );
    // global brings its default hidden lists first.
    assert!(
        resolved[..after_global]
            .iter()
            .all(|name| name.starts_with("hide-"))
    );
}

#[test]
fn template_store_rejects_duplicate_names() {
    let mut store = AgentTemplateStore::default();
    store.create(template()).unwrap();
    store.create(template()).unwrap_err();
}

#[tokio::test]
async fn template_store_round_trips_its_snapshots() {
    let root = std::env::temp_dir().join(format!("slopd-template-store-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("agent_templates");
    let mut saved = template();
    saved.defaults.sandbox = vec!["captured".into()];
    saved.defaults.sandbox_presets = vec![sandbox()];

    let mut store = AgentTemplateStore::default();
    store.create(saved).unwrap();
    store.save(&path).await.unwrap();
    let loaded = AgentTemplateStore::load(&path).await.unwrap();
    let loaded = loaded.get("reviewer").unwrap();
    assert!(loaded.version > 0);
    assert_eq!(loaded.defaults.sandbox[0], "captured");
    assert_eq!(
        loaded.defaults.sandbox_presets[0].description,
        "Captured sandbox"
    );
    drop(std::fs::remove_dir_all(root));
}

#[tokio::test]
async fn version_cursor_survives_reload_and_delete_recreate() {
    let root = std::env::temp_dir().join(format!(
        "slopd-template-version-store-{}",
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("agent_templates");
    let mut store = AgentTemplateStore::default();
    let first = store.create(template()).unwrap();
    store.save(&path).await.unwrap();

    let mut restarted = AgentTemplateStore::load(&path).await.unwrap();
    restarted.remove(&first.name, first.version).unwrap();
    restarted.save(&path).await.unwrap();

    let mut recreated_store = AgentTemplateStore::load(&path).await.unwrap();
    let recreated = recreated_store.create(template()).unwrap();
    assert!(recreated.version > first.version);
    drop(std::fs::remove_dir_all(root));
}

#[test]
fn version_tokens_stay_exact_in_json_clients() {
    let mut store = AgentTemplateStore {
        next_version: MAX_VERSION,
        ..Default::default()
    };
    let last = store.create(template()).unwrap();
    assert_eq!(last.version, MAX_VERSION);
    store
        .replace(&last.name, last.version, last.clone())
        .unwrap_err();
    assert_eq!(store.get(&last.name).unwrap().version, last.version);
}

#[tokio::test]
async fn edits_survive_restart_and_rejected_renames_preserve_both_definitions() {
    let root = std::env::temp_dir().join(format!("slopd-template-edit-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("agent_templates");
    let mut store = AgentTemplateStore::default();
    let original = store.create(template()).unwrap();
    let mut other = template();
    other.name = "other".into();
    other.description = "Destination definition".into();
    let other = store.create(other).unwrap();
    store.save(&path).await.unwrap();
    let mut store = AgentTemplateStore::load(&path).await.unwrap();
    let mut draft = original.clone();
    draft.name = "other".into();
    store
        .replace(&original.name, original.version, draft)
        .unwrap_err();
    assert_eq!(store.templates.len(), 2);
    assert_eq!(store.get(&original.name).unwrap().version, original.version);
    assert_eq!(
        toml::to_string(store.get("other").unwrap()).unwrap(),
        toml::to_string(&other).unwrap()
    );
    store.save(&path).await.unwrap();
    let mut store = AgentTemplateStore::load(&path).await.unwrap();
    assert_eq!(
        toml::to_string(store.get("other").unwrap()).unwrap(),
        toml::to_string(&other).unwrap()
    );
    let mut draft = original.clone();
    draft.name = "renamed".into();
    let renamed = store
        .replace(&original.name, original.version, draft)
        .unwrap();
    assert!(store.get(&original.name).is_none());
    assert!(store.remove("renamed", original.version).is_err());
    store.save(&path).await.unwrap();
    let store = AgentTemplateStore::load(&path).await.unwrap();
    assert_eq!(store.get("renamed").unwrap().version, renamed.version);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn an_instance_keeps_captured_behavior_when_live_entries_change() {
    let mut saved = template();
    saved.defaults.sandbox = vec!["captured".into()];
    saved.defaults.sandbox_presets = vec![sandbox()];
    let instance = saved.instantiate("new-agent".into(), "repo".into());

    let cfg = Config::default();
    let project = ProjectCfg {
        name: "repo".into(),
        dir: "/tmp".into(),
        ..Default::default()
    };

    assert_eq!(cfg.command_of(&instance), "agent --safe");
    assert_eq!(
        crate::test_support::without_default_hides(cfg.sandbox_of(&instance, &project)),
        ["global", "captured"]
    );

    saved.defaults.command.as_mut().unwrap().cmd = "edited command".into();
    assert_eq!(cfg.command_of(&instance), "agent --safe");
}

#[test]
fn capture_rejects_each_stale_sandbox_reference() {
    for missing in ["command", "agent", "transitive"] {
        let mut command = command();
        let mut source = SessionCfg {
            command_snapshot: Some(command.clone()),
            ..Default::default()
        };
        match missing {
            "command" => {
                command.sandbox = vec!["missing-command-preset".into()];
                source.command_snapshot = Some(command);
            }
            "agent" => source.sandbox = vec!["missing-agent-preset".into()],
            _ => {
                source.sandbox = vec!["invalid".into()];
                source.sandbox_snapshots = vec![SandboxPreset {
                    name: "invalid".into(),
                    requires: vec!["missing-dependency".into()],
                    ..Default::default()
                }];
            }
        }
        let before = toml::to_string(&source).unwrap();
        assert!(
            AgentTemplate::from_session(
                "copy".into(),
                String::new(),
                &source,
                &ProjectCfg::default(),
                &Config::default()
            )
            .is_err(),
            "{missing}"
        );
        assert_eq!(toml::to_string(&source).unwrap(), before);
    }
}

#[test]
fn snapshots_cannot_depend_on_unsnapshotted_live_presets() {
    let mut saved = template();
    saved.defaults.sandbox = vec!["captured".into()];
    saved.defaults.sandbox_presets = vec![SandboxPreset {
        requires: vec!["global".into()],
        ..sandbox()
    }];
    assert!(
        validate_definition(&saved)
            .unwrap_err()
            .to_string()
            .contains("unsnapshotted dependency")
    );
}

#[tokio::test]
async fn failed_catalog_commit_keeps_the_previous_generation_loadable() {
    let root =
        std::env::temp_dir().join(format!("slopd-template-failure-{}", uuid::Uuid::new_v4()));
    let path = root.join("agent_templates");
    let mut store = AgentTemplateStore::default();
    let original = store.create(template()).unwrap();
    store.save(&path).await.unwrap();
    store.remove(&original.name, original.version).unwrap();
    let mut replacement = template();
    replacement.name = "replacement".into();
    store.create(replacement).unwrap();
    let _fault = crate::paths::fail_writes(&path.join(".index.toml"));
    assert!(store.save(&path).await.is_err());
    let loaded = AgentTemplateStore::load(&path).await.unwrap();
    assert_eq!(
        toml::to_string(loaded.get(&original.name).unwrap()).unwrap(),
        toml::to_string(&original).unwrap()
    );
    assert!(loaded.get("replacement").is_none());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn arguments_survive_capture_persistence_and_instance_overrides() {
    let mut source = template().instantiate("source".into(), "repo".into());
    source.args = Some("--model 'two words'".into());
    let captured = AgentTemplate::capture(
        "with-arguments".into(),
        String::new(),
        &source,
        &ProjectCfg::default(),
        &Config::default(),
    )
    .unwrap();
    let loaded: AgentTemplate = toml::from_str(&toml::to_string(&captured).unwrap()).unwrap();
    let mut instance = loaded.instantiate("new".into(), "repo".into());
    assert_eq!(instance.args, source.args);
    assert_eq!(
        Config::default().command_of(&instance),
        "agent --safe --model 'two words'"
    );
    let mut overrides = instance.clone();
    overrides.args = None;
    loaded.apply_overrides(&mut instance, &overrides);
    assert_eq!(Config::default().command_of(&instance), "agent --safe");
    assert!(instance.command_snapshot.is_some());
}

#[tokio::test]
async fn generation_index_rejects_retired_uuid_identity() {
    let root = std::env::temp_dir().join(format!("slopd-template-id-{}", uuid::Uuid::new_v4()));
    let generation = "generation-11111111-1111-4111-8111-111111111111";
    std::fs::create_dir_all(root.join(generation)).unwrap();
    std::fs::write(
        root.join(".index.toml"),
        format!("next_version=1\ngeneration='{generation}'\n"),
    )
    .unwrap();
    assert!(
        AgentTemplateStore::load(&root)
            .await
            .unwrap_err()
            .to_string()
            .contains("invalid agent template generation")
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn uncommitted_catalog_files_are_not_loaded() {
    let root = std::env::temp_dir().join(format!(
        "slopd-template-uncommitted-{}",
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let definition = template();
    std::fs::write(
        root.join(format!("{}.toml", definition.name)),
        toml::to_string(&definition).unwrap(),
    )
    .unwrap();
    assert!(
        AgentTemplateStore::load(&root)
            .await
            .unwrap()
            .templates
            .is_empty()
    );
    std::fs::write(root.join(".index.toml"), "next_version=1\n").unwrap();
    AgentTemplateStore::load(&root).await.unwrap_err();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn portable_worker_policy_copies_without_relationship_identity() {
    let mut source = SessionCfg {
        name: "source".into(),
        worker: true,
        parent: "parent".into(),
        parent_id: "stable-parent".into(),
        ..Default::default()
    };
    source.workers.enabled = false;
    source.workers.all_templates = false;
    source.workers.templates.insert("review".into());
    source.permissions = crate::config::WorkerAccess::none().into();
    let template = AgentTemplate::capture(
        "policy".into(),
        String::new(),
        &source,
        &ProjectCfg::default(),
        &Config::default(),
    )
    .unwrap();
    let encoded = toml::to_string(&template).unwrap();
    let restored: AgentTemplate = toml::from_str(&encoded).unwrap();
    let child = restored.instantiate("copy".into(), "repo".into());
    assert_eq!(child.workers, source.workers);
    assert_eq!(child.permissions, source.permissions);
    assert!(child.parent_id.is_empty());
    assert!(!child.worker);
    let mut overrides = child.clone();
    overrides.workers.enabled = true;
    let mut edited = child;
    restored.apply_overrides(&mut edited, &overrides);
    assert!(edited.workers.enabled);
    assert!(
        !restored.defaults.workers.enabled,
        "template is a copy, not a live reference"
    );
}
