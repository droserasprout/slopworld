use super::*;
use crate::config::{Config, ProjectCfg};

fn template() -> AgentTemplate {
    AgentTemplate {
        name: "reviewer".into(),
        version: 0,
        description: "Review changes".into(),
        defaults: AgentTemplateDefaults {
            permissions: Default::default(),
            workers: Default::default(),
            command: Some("bash".into()),
            cmd: None,
            args: None,
            sandbox: vec![],
            allow: Default::default(),
            profile: None,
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
fn presets_resolve_from_the_live_catalog() {
    let mut instance = template().instantiate("agent".into(), "repo".into());
    instance.command = "codex".into();
    instance.sandbox = vec!["claude".into()];
    assert_eq!(
        crate::test_support::without_default_hides(
            Config::default().sandbox_of(&instance, &ProjectCfg::default())
        ),
        ["global", "codex", "claude"]
    );
}

#[test]
fn template_store_rejects_duplicate_names() {
    let mut store = AgentTemplateStore::default();
    store.create(template()).unwrap();
    store.create(template()).unwrap_err();
}

#[tokio::test]
async fn template_store_round_trips_preset_names() {
    let root = crate::test_support::fixture("template-store");
    let path = root.join("agent_templates");
    let mut saved = template();
    saved.defaults.sandbox = vec!["claude".into()];

    let mut store = AgentTemplateStore::default();
    store.create(saved).unwrap();
    store.save(&path).await.unwrap();
    let loaded = AgentTemplateStore::load(&path).await.unwrap();
    let loaded = loaded.get("reviewer").unwrap();
    assert!(loaded.version > 0);
    assert_eq!(loaded.defaults.sandbox, ["claude"]);
    assert_eq!(loaded.defaults.command.as_deref(), Some("bash"));
}

#[tokio::test]
async fn template_store_round_trips_switches_and_profile() {
    let root = crate::test_support::fixture("template-store-access");
    let path = root.join("agent_templates");
    let mut saved = template();
    saved.defaults.allow = [("ssh".to_string(), true), ("containers".to_string(), false)].into();
    saved.defaults.profile = Some("work".into());

    let mut store = AgentTemplateStore::default();
    store.create(saved.clone()).unwrap();
    store.save(&path).await.unwrap();
    let loaded = AgentTemplateStore::load(&path).await.unwrap();
    let loaded = loaded.get("reviewer").unwrap();
    assert_eq!(loaded.defaults.allow, saved.defaults.allow);
    assert_eq!(loaded.defaults.profile.as_deref(), Some("work"));

    // A template without them stores neither and loads with none.
    let mut plain = template();
    plain.name = "plain".into();
    let text = toml::to_string(&plain).unwrap();
    assert!(
        !text.contains("allow") && !text.contains("profile"),
        "{text}"
    );
    let plain: AgentTemplate = toml::from_str(&text).unwrap();
    assert!(plain.defaults.allow.is_empty() && plain.defaults.profile.is_none());
}

#[test]
fn template_switches_and_profile_reach_agents_and_captures() {
    let mut template = template();
    template.defaults.allow = [("ssh".to_string(), true)].into();
    template.defaults.profile = Some("work".into());
    let agent = template.instantiate("agent".into(), "repo".into());
    assert_eq!(agent.allow, template.defaults.allow);
    assert_eq!(agent.profile, "work");

    // The editor's form wins over the template, including switches it turned off.
    let mut base = template.instantiate("agent".into(), "repo".into());
    let form = SessionCfg {
        allow: [("ssh".to_string(), false)].into(),
        profile: "home".into(),
        ..agent.clone()
    };
    template.apply_overrides(&mut base, &form);
    assert_eq!(base.allow, form.allow);
    assert_eq!(base.profile, "home");

    let captured = AgentTemplate::capture("copy".into(), String::new(), &agent).unwrap();
    assert_eq!(captured.defaults.allow, template.defaults.allow);
    assert_eq!(captured.defaults.profile.as_deref(), Some("work"));
    let unprofiled = SessionCfg {
        profile: String::new(),
        ..agent
    };
    let captured = AgentTemplate::capture("copy".into(), String::new(), &unprofiled).unwrap();
    assert!(captured.defaults.profile.is_none());
}

#[test]
fn template_rejects_unknown_switches_and_bad_profiles() {
    let mut store = AgentTemplateStore::default();
    let mut unknown = template();
    unknown.defaults.allow = [("no-such-switch".to_string(), true)].into();
    assert!(
        store
            .create(unknown)
            .unwrap_err()
            .to_string()
            .contains("unknown sandbox switch")
    );
    let mut bad = template();
    bad.defaults.profile = Some("../escape".into());
    store.create(bad).unwrap_err();
}

#[tokio::test]
async fn version_cursor_survives_reload_and_delete_recreate() {
    let root = crate::test_support::fixture("template-version-store");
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
    let root = crate::test_support::fixture("template-edit");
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
}

#[test]
fn capture_rejects_an_unavailable_command_preset() {
    let source = SessionCfg {
        command: "missing-command-preset".into(),
        ..Default::default()
    };
    AgentTemplate::from_session("copy".into(), String::new(), &source).unwrap_err();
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
    let captured = AgentTemplate::capture("with-arguments".into(), String::new(), &source).unwrap();
    let loaded: AgentTemplate = toml::from_str(&toml::to_string(&captured).unwrap()).unwrap();
    let mut instance = loaded.instantiate("new".into(), "repo".into());
    assert_eq!(instance.args, source.args);
    let bash = crate::shells::command("bash").unwrap();
    assert_eq!(
        crate::sandbox::shell_split(&Config::default().command_of(&instance)).unwrap(),
        [bash.as_str(), "--model", "two words"]
    );
    let mut overrides = instance.clone();
    overrides.args = None;
    loaded.apply_overrides(&mut instance, &overrides);
    assert_eq!(
        crate::sandbox::shell_split(&Config::default().command_of(&instance)).unwrap(),
        [bash]
    );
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
    let root = crate::test_support::fixture("template-uncommitted");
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
    let template = AgentTemplate::capture("policy".into(), String::new(), &source).unwrap();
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
