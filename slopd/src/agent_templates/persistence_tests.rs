//! Persistence of committed catalog indexes across daemon restarts.

use super::*;

#[tokio::test]
async fn catalog_reload_preserves_templates_and_version_cursor() {
    let root = std::env::temp_dir().join(format!("slopd-template-marker-{}", uuid::Uuid::new_v4()));
    let mut store = AgentTemplateStore::default();
    let template = store
        .create(toml::from_str("name = 'personal'\n[defaults]\ncmd = 'agent'\n").unwrap())
        .unwrap();
    store.next_version = 42;
    store.save(&root).await.unwrap();
    let loaded = AgentTemplateStore::load(&root).await.unwrap();
    assert_eq!(loaded.next_version, 42);
    assert_eq!(loaded.templates.len(), 1);
    assert_eq!(
        toml::to_string(loaded.get("personal").unwrap()).unwrap(),
        toml::to_string(&template).unwrap()
    );
    loaded.save(&root).await.unwrap();
    assert_eq!(
        AgentTemplateStore::load(&root).await.unwrap().next_version,
        42
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_saved_template_without_permissions_does_not_gain_a_new_templates_defaults() {
    use crate::config::AgentPermissions;
    let text = "name = 'personal'\n[defaults]\ncmd = 'agent'\n";
    let saved = saved_template(text).unwrap();
    assert_eq!(saved.defaults.permissions, AgentPermissions::unstated());
    let created: AgentTemplate = toml::from_str(text).unwrap();
    assert_eq!(created.defaults.permissions, AgentPermissions::default());
}

#[test]
fn unknown_index_fields_still_fail() {
    toml::from_str::<TemplateIndex>(
        "next_version = 42\ngeneration = 'generation-example'\nunknown = 1\n",
    )
    .map(|_| ())
    .expect_err("unknown index fields must be rejected");
}

#[tokio::test]
async fn saves_keep_only_the_committed_and_previous_generations() {
    let root = tempfile::tempdir().unwrap();
    let mut store = AgentTemplateStore::default();
    store
        .create(toml::from_str("name = 'personal'\n[defaults]\ncmd = 'agent'\n").unwrap())
        .unwrap();
    for version in 1..=3 {
        store.next_version = 40 + version;
        store.save(root.path()).await.unwrap();
    }
    let generations = std::fs::read_dir(root.path())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("generation-")
        })
        .count();
    assert_eq!(generations, 2);
    let loaded = AgentTemplateStore::load(root.path()).await.unwrap();
    assert_eq!((loaded.next_version, loaded.templates.len()), (43, 1));
}
