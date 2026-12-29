use crate::agent_templates::AgentTemplateStore;
use crate::config::{Config, ProjectCfg, SessionCfg};
use crate::desktop::Environment;

#[tokio::test]
async fn template_creation_uses_destination_project_mounts() {
    let root = crate::test_support::fixture("template-mounts");
    let source_mount = root.join("source-mount");
    let destination_mount = root.join("destination-mount");
    std::fs::create_dir_all(&source_mount).unwrap();
    std::fs::create_dir_all(&destination_mount).unwrap();
    let manager = crate::session::test_manager(Config {
        projects: ["repo", "extra"]
            .into_iter()
            .map(|name| ProjectCfg {
                name: name.into(),
                dir: root.to_string_lossy().into_owned(),
                mounts: vec![crate::config::Mount {
                    from: if name == "repo" {
                        &source_mount
                    } else {
                        &destination_mount
                    }
                    .to_string_lossy()
                    .into_owned(),
                    to: format!("/mnt/{name}"),
                    mode: crate::config::MountMode::Ro,
                }],
                ..Default::default()
            })
            .collect(),
        sessions: vec![SessionCfg::named("source").in_project("repo")],
        ..Default::default()
    });
    crate::application::TemplateOperations::new(&crate::application::Application::from_runtime(
        &manager,
    ))
    .capture_agent_template("source", "reviewer".into(), "".into())
    .await
    .unwrap();
    crate::application::TemplateOperations::new(&crate::application::Application::from_runtime(
        &manager,
    ))
    .create_from_agent_template("reviewer", "new-agent".into(), "extra".into(), None, None)
    .await
    .unwrap();
    let cfg = manager.config().await;
    let session = cfg.session("new-agent").unwrap();
    assert_eq!(session.project, "extra");
    let project = cfg.project("extra").unwrap();
    let table = crate::presets::table();
    let presets = crate::sandbox::presets_for(&cfg, session, project, &table).unwrap();
    let plan = crate::sandbox::build_plan(
        &cfg,
        session,
        project,
        &presets,
        &crate::worktrees::Store::default(),
        &Environment::inherited(),
    )
    .unwrap();
    assert!(plan.mounts.windows(3).any(|args| args
        == [
            "--ro-bind",
            destination_mount.to_str().unwrap(),
            "/mnt/extra"
        ]));
    assert!(!plan.mounts.iter().any(|arg| arg == "/mnt/repo"));
    manager
        .application
        .templates
        .store_for_test()
        .write()
        .await
        .templates[0]
        .defaults
        .autostart = Some(true);
    crate::application::TemplateOperations::new(&crate::application::Application::from_runtime(
        &manager,
    ))
    .create_from_agent_template(
        "reviewer",
        "stopped-agent".into(),
        "repo".into(),
        None,
        Some(false),
    )
    .await
    .unwrap();
    assert!(
        !manager
            .config()
            .await
            .session("stopped-agent")
            .unwrap()
            .autostart
    );
}

#[tokio::test]
async fn saving_a_template_persists_it_separately_from_config() {
    let root = crate::test_support::fixture("template-test");
    let manager = crate::session::test_manager(Config {
        projects: vec![ProjectCfg::at("repo", root.to_string_lossy().into_owned())],
        sessions: vec![SessionCfg::named("agent").in_project("repo")],
        ..Default::default()
    });

    crate::application::TemplateOperations::new(&crate::application::Application::from_runtime(
        &manager,
    ))
    .capture_agent_template("agent", "reviewer".into(), "Review changes".into())
    .await
    .unwrap();
    assert_eq!(manager.application.templates.list().await.len(), 1);
    let loaded = AgentTemplateStore::load(&AgentTemplateStore::path_for(manager.cfg_path()))
        .await
        .unwrap();
    let saved = loaded.get("reviewer").unwrap();
    assert_eq!(saved.description, "Review changes");
    assert_eq!(
        toml::to_string(saved).unwrap(),
        toml::to_string(&manager.application.templates.list().await[0]).unwrap()
    );
    assert_eq!(
        std::fs::read_to_string(manager.cfg_path()).unwrap(),
        toml::to_string_pretty(&manager.config().await.settings).unwrap()
    );
}

#[tokio::test]
async fn rejected_template_capture_leaves_catalog_unchanged() {
    let root =
        std::env::temp_dir().join(format!("slopd-template-rejected-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let app = crate::application::test_application(Config {
        projects: vec![ProjectCfg::at("repo", root.to_string_lossy().into_owned())],
        sessions: vec![
            SessionCfg {
                name: "worker".into(),
                project: "repo".into(),
                worker: true,
                ..Default::default()
            },
            SessionCfg {
                name: "unavailable".into(),
                project: "repo".into(),
                command: "missing-command-for-capture-test".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    let operations = crate::application::TemplateOperations::new(&app);
    for (source, expected) in [
        ("worker", "task-owned worker"),
        ("unavailable", "is unavailable"),
        ("missing", "no configured agent"),
    ] {
        let error = operations
            .capture_agent_template(source, "rejected".into(), String::new())
            .await
            .unwrap_err();
        assert!(error.to_string().contains(expected), "{error:#}");
        assert!(app.services.templates.list().await.is_empty());
    }
    assert!(!AgentTemplateStore::path_for(app.workspace.settings_path()).exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn saving_a_template_does_not_wait_for_the_session_lock() {
    let root = crate::test_support::fixture("template-lock");
    let manager = crate::session::test_manager(Config {
        projects: vec![ProjectCfg::at("repo", root.to_string_lossy().into_owned())],
        sessions: vec![SessionCfg::named("agent").in_project("repo")],
        ..Default::default()
    });
    // A lifecycle change holds the exclusive boundary for the whole capture.
    let (held_tx, held_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
    let holder = {
        let manager = manager.clone();
        tokio::spawn(async move {
            manager
                .session_operation(async {
                    held_tx.send(()).unwrap();
                    drop(release_rx.await);
                })
                .await;
        })
    };
    held_rx.await.unwrap();

    let saved = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        crate::application::TemplateOperations::new(
            &crate::application::Application::from_runtime(&manager),
        )
        .capture_agent_template("agent", "reviewer".into(), String::new()),
    )
    .await
    .expect("template capture waited for the session lock")
    .unwrap();
    assert_eq!(saved.name, "reviewer");

    release_tx.send(()).unwrap();
    holder.await.unwrap();
}

#[tokio::test]
async fn renaming_a_template_renames_it_in_library_items() {
    use crate::config::{LibraryItemCfg, LibraryItemKind};
    let root = crate::test_support::fixture("template-rename");
    let item = |name: &str, template: &str| LibraryItemCfg {
        agent_template: template.into(),
        project: "repo".into(),
        ..LibraryItemCfg::named(name)
            .with_kind(LibraryItemKind::Prompt)
            .with_text("Review the change")
    };
    let app = crate::application::test_application(Config {
        projects: vec![ProjectCfg::at("repo", root.to_string_lossy().into_owned())],
        sessions: vec![SessionCfg::named("agent").in_project("repo")],
        library: vec![item("review", "old"), item("other", "unrelated")],
        ..Default::default()
    });
    let operations = crate::application::TemplateOperations::new(&app);
    let saved = operations
        .capture_agent_template("agent", "old".into(), String::new())
        .await
        .unwrap();
    let templates = || async {
        let library = crate::application::library::Library::new(&app)
            .library()
            .await;
        library
            .into_iter()
            .map(|item| item.agent_template)
            .collect::<Vec<_>>()
    };

    let mut renamed = saved.clone();
    renamed.name = "new".into();
    // A refused edit changes no reference.
    let mut stale = renamed.clone();
    stale.version += 1;
    operations
        .replace_agent_template("old", stale)
        .await
        .unwrap_err();
    assert_eq!(templates().await, ["old", "unrelated"]);

    // So does a Library that cannot be saved, before the template has its new name.
    let config = app.workspace.settings_path().parent().unwrap().to_owned();
    let broken = config.join("prompts/broken.toml");
    std::fs::create_dir_all(broken.parent().unwrap()).unwrap();
    std::fs::write(&broken, "not toml").unwrap();
    operations
        .replace_agent_template("old", renamed.clone())
        .await
        .unwrap_err();
    assert_eq!(app.services.templates.list().await[0].name, "old");
    std::fs::remove_file(&broken).unwrap();

    operations
        .replace_agent_template("old", renamed)
        .await
        .unwrap();
    assert_eq!(templates().await, ["new", "unrelated"]);
}
