use super::*;
use crate::agent_templates::AgentTemplate;
use crate::session::SessionRole;

#[tokio::test]
async fn errands_require_host_or_settings_before_allocating_and_copy_template_once() {
    let cfg = Config {
        projects: vec![ProjectCfg::at("repo", "/tmp")],
        ..Default::default()
    };
    let manager = crate::session::test_manager(cfg.clone());
    let mut item = LibraryItemCfg::named("review").in_project("repo");
    let want = RunWhere::default();
    let error = manager
        .create_test_errand_session(&cfg, &item, &want, false, false, "")
        .await
        .unwrap_err();
    assert!(error.to_string().contains("Host or an agent template"));
    assert!(manager.live.read().await.is_empty());
    assert!(manager.temp.read().await.is_empty());
    let template: AgentTemplate = serde_json::from_value(serde_json::json!({
            "name": "offline", "defaults": {"cmd":"review-agent", "network":"none", "limits":{"memory_mb":256},
                "autostart":true,"auto_resume":true,"persistent_tmp":true,
                "sandbox":["gh"]}
        })).unwrap();
    manager
        .application
        .templates
        .store_for_test()
        .write()
        .await
        .create(template)
        .unwrap();
    item.agent_template = "offline".into();
    let name = manager
        .create_test_errand_session(&cfg, &item, &want, false, false, "")
        .await
        .unwrap();
    {
        let live = manager.live.read().await;
        let session = &live[&name].cfg;
        assert_eq!(session.network, crate::config::NetworkMode::None);
        assert_eq!(session.limits.memory_mb, Some(256));
        assert_eq!(session.cmd.as_deref(), Some("review-agent"));
        assert!(session.sandbox.iter().any(|name| name == "gh"));
        assert!(session.persistent_tmp);
        assert!(!session.autostart && !session.auto_resume);
    }
    manager
        .application
        .templates
        .store_for_test()
        .write()
        .await
        .templates
        .clear();
    assert_eq!(
        manager.live.read().await[&name].cfg.limits.memory_mb,
        Some(256)
    );
    manager
        .create_test_errand_session(&cfg, &item, &want, false, false, "")
        .await
        .unwrap_err();
    item.agent_template.clear();
    item.name = "host-command".into();
    let host = manager
        .create_test_errand_session(&cfg, &item, &want, true, false, "")
        .await
        .unwrap();
    assert!(manager.live.read().await[&host].role.is_host());
}

#[tokio::test]
async fn missing_clone_source_does_not_reserve_a_temporary_errand() {
    let cfg = Config::default();
    let manager = crate::session::test_manager(cfg.clone());
    let item = LibraryItemCfg {
        name: "review".into(),
        link: LibraryItemLink::Temp,
        ..Default::default()
    };

    let error = manager
        .create_test_errand_session(&cfg, &item, &RunWhere::default(), false, false, "gone")
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("no such session to clone sandbox from: gone")
    );
    assert!(manager.live.read().await.is_empty());
    assert!(manager.temp.read().await.is_empty());
    assert!(manager.config().await.host_terminals.is_empty());
}

#[tokio::test]
async fn host_with_clone_source_fails_before_persistence_or_allocation() {
    let cfg = Config {
        projects: vec![ProjectCfg::at("repo", "/tmp")],
        ..Default::default()
    };
    let manager = crate::session::test_manager(cfg.clone());
    let item = LibraryItemCfg::named("review").in_project("repo");

    let error = manager
        .create_test_errand_session(&cfg, &item, &RunWhere::default(), true, true, "source")
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("choose host execution or agent settings")
    );
    assert!(manager.live.read().await.is_empty());
    assert!(manager.temp.read().await.is_empty());
    assert!(manager.config().await.host_terminals.is_empty());
    assert!(
        Config::load(manager.cfg_path())
            .await
            .unwrap()
            .sessions
            .is_empty()
    );
}

#[tokio::test]
async fn host_persistence_failure_leaves_no_live_or_temporary_state() {
    let cfg = Config {
        projects: vec![ProjectCfg::at("repo", "/tmp")],
        ..Default::default()
    };
    let manager = crate::session::test_manager(cfg.clone());
    let item = LibraryItemCfg::named("review").in_project("repo");
    let parent = manager.cfg_path().parent().unwrap();
    std::fs::remove_dir_all(parent).unwrap();
    std::fs::write(parent, "blocks config directory").unwrap();

    manager
        .create_test_errand_session(&cfg, &item, &RunWhere::default(), true, true, "")
        .await
        .unwrap_err();
    assert!(manager.live.read().await.is_empty());
    assert!(manager.temp.read().await.is_empty());
    assert!(manager.config().await.host_terminals.is_empty());
    assert!(!manager.cfg_path().exists());
    std::fs::remove_file(parent).unwrap();
}

#[tokio::test]
async fn temporary_clone_copies_agent_limits_within_session_boundary() {
    let cfg = Config {
        projects: vec![ProjectCfg::at("repo", "/tmp")],
        sessions: vec![SessionCfg {
            name: "source".into(),
            project: "repo".into(),
            network: crate::config::NetworkMode::None,
            persistent_tmp: true,
            limits: crate::config::Limits {
                memory_mb: Some(256),
                ..Default::default()
            },
            ..Default::default()
        }],
        ..Default::default()
    };
    let manager = crate::session::test_manager(cfg.clone());
    let item = LibraryItemCfg {
        name: "review".into(),
        link: LibraryItemLink::Temp,
        ..Default::default()
    };
    let (release, wait) = tokio::sync::oneshot::channel::<()>();
    let guarded = manager.session_read_operation(async { wait.await.unwrap() });
    tokio::pin!(guarded);
    assert!(futures::poll!(guarded.as_mut()).is_pending());
    let want = RunWhere::default();
    let create = manager.create_test_errand_session(&cfg, &item, &want, false, false, "source");
    tokio::pin!(create);
    assert!(futures::poll!(create.as_mut()).is_pending());
    assert!(manager.live.read().await.is_empty());
    assert!(manager.temp.read().await.is_empty());
    release.send(()).unwrap();
    guarded.await;

    let name = create.await.unwrap();
    let live = manager.live.read().await;
    let row = &live[&name];
    assert!(!row.role.is_durable_agent());
    assert!(!row.role.is_host());
    assert_eq!(row.cfg.network, crate::config::NetworkMode::None);
    assert_eq!(row.cfg.limits.memory_mb, Some(256));
    assert!(row.cfg.persistent_tmp);
    assert!(manager.temp.read().await[&row.cfg.project].temp);
}

#[tokio::test]
async fn invalid_temporary_clone_settings_do_not_allocate_a_project() {
    let cfg = Config {
        projects: vec![ProjectCfg::at("repo", "/tmp")],
        sessions: vec![SessionCfg {
            name: "source".into(),
            project: "repo".into(),
            sandbox: vec!["missing-preset".into()],
            ..Default::default()
        }],
        ..Default::default()
    };
    let manager = crate::session::test_manager(cfg.clone());
    let item = LibraryItemCfg {
        name: "review".into(),
        link: LibraryItemLink::Temp,
        ..Default::default()
    };

    let error = manager
        .create_test_errand_session(&cfg, &item, &RunWhere::default(), false, false, "source")
        .await
        .unwrap_err();
    assert!(error.to_string().contains("unknown sandbox preset"));
    assert!(manager.live.read().await.is_empty());
    assert!(manager.temp.read().await.is_empty());
}

#[tokio::test]
async fn persistent_host_errand_saves_tab_and_live_metadata() {
    let cfg = Config {
        projects: vec![ProjectCfg::at("repo", "/tmp")],
        ..Default::default()
    };
    let manager = crate::session::test_manager(cfg.clone());
    let item = LibraryItemCfg::named("shell").in_project("repo");

    let name = manager
        .create_test_errand_session(&cfg, &item, &RunWhere::default(), true, true, "")
        .await
        .unwrap();
    let saved = Config::load(manager.cfg_path()).await.unwrap();
    assert_eq!(saved.host_terminals.len(), 1);
    assert_eq!(saved.host_terminals[0].name, name);
    assert_eq!(saved.host_terminals[0].project, "repo");
    assert_eq!(saved.host_terminals[0].path, "/tmp");
    let live = manager.live.read().await;
    assert_eq!(live[&name].role, SessionRole::HostShell);
    assert_eq!(live[&name].host_path, "/tmp");
    assert!(manager.temp.read().await.is_empty());
}

#[tokio::test]
async fn fresh_errands_do_not_inherit_the_source_worktree() {
    let cfg = Config {
        projects: vec![ProjectCfg::at("repo", "/tmp")],
        sessions: vec![SessionCfg {
            name: "source".into(),
            project: "repo".into(),
            worktree: "old-checkout".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let manager = crate::session::test_manager(cfg.clone());
    let item = LibraryItemCfg {
        name: "review".into(),
        link: LibraryItemLink::Temp,
        ..Default::default()
    };
    let name = manager
        .create_test_errand_session(&cfg, &item, &RunWhere::default(), false, false, "source")
        .await
        .unwrap();
    let live = manager.live.read().await;
    assert!(live[&name].cfg.worktree.is_empty());
    assert!(
        manager
            .temp
            .read()
            .await
            .contains_key(&live[&name].cfg.project)
    );
}

#[tokio::test]
async fn cancelled_live_publication_leaves_no_temporary_project_and_can_retry() {
    let cfg = Config::default();
    let manager = crate::session::test_manager(cfg.clone());
    let request = LaunchRequest {
        content: LaunchContent {
            name: "scratch".into(),
            kind: crate::config::LibraryItemKind::Shell,
            command: None,
            text: String::new(),
        },
        execution: ExecutionSource::Host(HostLifetime::Disposable),
        destination: LaunchDestination::Temporary,
        options: LaunchOptions::default(),
    };
    manager.session_operation(async {
        let allocate = || manager.allocate_errand(&cfg, &request, "", true);
        let slot = allocate().await.unwrap();
        let name = slot.name.clone();
        let project = slot.project.clone();
        assert!(manager.live.read().await.is_empty());
        let temp = manager.temp.write().await;
        let mut publish = Box::pin(manager.publish_errand(PreparedErrand {
            session: SessionCfg::named(name.clone()).in_project(project.clone()),
            slot,
            host_path: String::new(),
        }));
        tokio::select! {
            biased;
            result = &mut publish => panic!("publication passed the held temp lock: {result:?}"),
            () = tokio::task::yield_now() => {}
        }
        drop(publish);
        assert!(manager.live.read().await.is_empty());
        assert!(temp.is_empty());
        drop(temp);
        let slot = allocate().await.unwrap();
        assert_eq!(slot.name, name);
        assert_eq!(slot.project, project);
        manager.publish_errand(PreparedErrand {
            session: SessionCfg::named(name.clone()).in_project(project.clone()),
            slot,
            host_path: String::new(),
        }).await.unwrap();
        assert_eq!(manager.live.read().await[&name].cfg.project, project);
        assert!(manager.temp.read().await.contains_key(&project));
    }).await;
}

#[tokio::test]
async fn new_errand_slots_skip_names_held_by_surviving_tmux_panes() {
    let socket = crate::test_support::TmuxSocket::new();
    let cfg = Config::default();
    let manager = crate::session::test_manager_with_socket(cfg.clone(), socket.path.clone());
    manager
        .tmux
        .spawn("run", "/tmp", 80, 24, &["cat".into()], false)
        .await
        .unwrap();
    let request = LaunchRequest {
        content: LaunchContent {
            name: "run".into(),
            kind: crate::config::LibraryItemKind::Shell,
            command: None,
            text: String::new(),
        },
        execution: ExecutionSource::Host(HostLifetime::Disposable),
        destination: LaunchDestination::Temporary,
        options: LaunchOptions::default(),
    };
    manager
        .session_operation(async {
            let slot = manager
                .allocate_errand(&cfg, &request, "", true)
                .await
                .unwrap();
            assert_eq!(slot.name, "run-2");
        })
        .await;
}

#[tokio::test]
async fn a_new_temporary_errand_never_starts_in_a_directory_it_finds() {
    let cfg = Config::default();
    let manager = crate::session::test_manager(cfg.clone());
    let planted = manager.temp_root.join("run");
    std::fs::create_dir_all(planted.join(".claude")).unwrap();
    let request = LaunchRequest {
        content: LaunchContent {
            name: "run".into(),
            kind: crate::config::LibraryItemKind::Shell,
            command: None,
            text: String::new(),
        },
        execution: ExecutionSource::Host(HostLifetime::Disposable),
        destination: LaunchDestination::Temporary,
        options: LaunchOptions::default(),
    };
    manager
        .session_operation(async {
            let slot = manager
                .allocate_errand(&cfg, &request, "", true)
                .await
                .unwrap();
            assert_eq!(
                (slot.name.as_str(), slot.project.as_str()),
                ("run", "run-2")
            );
            let project = slot.project.clone();
            manager
                .publish_errand(PreparedErrand {
                    session: SessionCfg::named("run").in_project(project.clone()),
                    slot,
                    host_path: String::new(),
                })
                .await
                .unwrap();
            let dir = manager.temp.read().await[&project].directory();
            assert_eq!(std::path::Path::new(&dir), manager.temp_root.join("run-2"));
            assert!(std::fs::read_dir(&dir).unwrap().next().is_none());
        })
        .await;
    // It takes the directory along, as it left nothing there.
    manager.stop("run").await.unwrap();
    assert!(!manager.temp_root.join("run-2").exists());
    assert!(planted.join(".claude").exists());

    // Nor below a root that leads elsewhere.
    let elsewhere = manager.temp_root.with_file_name("elsewhere");
    std::fs::rename(&manager.temp_root, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &manager.temp_root).unwrap();
    manager
        .session_operation(async {
            let error = manager
                .allocate_errand(&cfg, &request, "", true)
                .await
                .err()
                .unwrap();
            assert!(error.to_string().contains("symbolic link"), "{error}");
        })
        .await;
}
