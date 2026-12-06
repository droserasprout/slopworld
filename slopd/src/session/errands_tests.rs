use super::*;
use crate::agent_templates::AgentTemplate;
use crate::session::SessionRole;

fn editor_request() -> (Config, LibraryItemCfg, RunWhere) {
    let cfg = Config {
        projects: vec![ProjectCfg {
            name: "repo".into(),
            dir: "/tmp".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let item = LibraryItemCfg {
        name: "edit-file.rs".into(),
        project: "repo".into(),
        host: true,
        kind: LibraryItemKind::Shell,
        command: Some("micro /tmp/file.rs".into()),
        ..Default::default()
    };
    let want = RunWhere {
        context: LaunchContext {
            intent: "edit".into(),
            reader: ReaderContext {
                path: "/tmp/file.rs".into(),
                scope: "scope/id/main".into(),
                ..Default::default()
            },
            ..Default::default()
        },
        ..Default::default()
    };
    (cfg, item, want)
}

#[tokio::test]
async fn editor_reopens_share_running_session_but_not_other_readers_or_stopped_runs() {
    let (cfg, item, mut want) = editor_request();
    let manager = crate::session::test_manager(cfg.clone());
    let name = manager
        .create_test_errand_session(&cfg, &item, &want, true, false, "")
        .await
        .unwrap();
    manager.live.write().await.get_mut(&name).unwrap().state = State::Working;
    want.context.reader.line = 12;
    let (first, second) = tokio::join!(
        manager.create_test_errand_session(&cfg, &item, &want, true, false, ""),
        manager.create_test_errand_session(&cfg, &item, &want, true, false, ""),
    );
    assert_eq!(first.unwrap(), name);
    assert_eq!(second.unwrap(), name);
    assert_eq!(manager.live.read().await.len(), 1);
    assert_eq!(manager.live.read().await[&name].launch.reader.line, 0);

    let mut different = want.clone();
    different.context.reader.path = "/tmp/other.rs".into();
    let other = manager
        .create_test_errand_session(&cfg, &item, &different, true, false, "")
        .await
        .unwrap();
    assert_ne!(other, name);
    different = want.clone();
    different.context.reader.scope = "scope/other/main".into();
    let other = manager
        .create_test_errand_session(&cfg, &item, &different, true, false, "")
        .await
        .unwrap();
    assert_ne!(other, name);

    for intent in ["view", "diff"] {
        different = want.clone();
        different.context.intent = intent.into();
        let other = manager
            .create_test_errand_session(&cfg, &item, &different, true, false, "")
            .await
            .unwrap();
        assert_ne!(other, name);
    }
    manager.live.write().await.get_mut(&name).unwrap().state = State::Down;
    let replacement = manager
        .create_test_errand_session(&cfg, &item, &want, true, false, "")
        .await
        .unwrap();
    assert_ne!(replacement, name);
}

#[tokio::test]
async fn unscoped_editor_reopen_does_not_allocate_another_temporary_project() {
    let (cfg, item, mut want) = editor_request();
    want.temp = true;
    want.context.reader.scope.clear();
    let manager = crate::session::test_manager(cfg.clone());
    let name = manager
        .create_test_errand_session(&cfg, &item, &want, true, false, "")
        .await
        .unwrap();
    manager.live.write().await.get_mut(&name).unwrap().state = State::Working;
    let reopened = manager
        .create_test_errand_session(&cfg, &item, &want, true, false, "")
        .await
        .unwrap();
    assert_eq!(reopened, name);
    assert_eq!(manager.temp.read().await.len(), 1);
}

#[tokio::test]
async fn reader_intent_keeps_display_and_scope_without_encoding_them_in_name() {
    let cfg = Config {
        projects: vec![ProjectCfg {
            name: "repo".into(),
            dir: "/tmp".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let manager = crate::session::test_manager(cfg.clone());
    let item = LibraryItemCfg {
        name: "link-file.rs [repo / Main checkout]".into(),
        project: "repo".into(),
        host: true,
        kind: LibraryItemKind::Shell,
        command: Some("less /tmp/file.rs".into()),
        ..Default::default()
    };
    let want = RunWhere {
        context: LaunchContext {
            intent: "view".into(),
            reader: ReaderContext {
                path: "/tmp/file.rs".into(),
                key: "/tmp/file.rs".into(),
                scope: "scope/id/main".into(),
                pinned: true,
                line: 8,
            },
            ..Default::default()
        },
        ..Default::default()
    };
    let name = manager
        .create_test_errand_session(&cfg, &item, &want, true, false, "")
        .await
        .unwrap();
    assert!(crate::storage_id::valid(&name));
    let second_name = manager
        .create_test_errand_session(&cfg, &item, &want, true, false, "")
        .await
        .unwrap();
    assert!(crate::storage_id::valid(&second_name));
    assert_ne!(name, second_name);
    let live = manager.live.read().await;
    let row = &live[&name];
    assert_eq!(
        row.cfg.label.as_deref(),
        Some("file.rs [repo / Main checkout]")
    );
    assert_eq!(row.launch.intent, "view");
    assert_eq!(row.launch.reader.scope, "scope/id/main");
    assert_eq!(row.launch.reader.path, "/tmp/file.rs");
    assert!(row.launch.reader.pinned);
    assert_eq!(row.launch.reader.line, 8);
}

#[tokio::test]
async fn errands_require_host_or_settings_before_allocating_and_copy_template_once() {
    let cfg = Config {
        projects: vec![ProjectCfg {
            name: "repo".into(),
            dir: "/tmp".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let manager = crate::session::test_manager(cfg.clone());
    let mut item = LibraryItemCfg {
        name: "review".into(),
        project: "repo".into(),
        ..Default::default()
    };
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
                "sandbox":["captured"], "sandbox_presets":[{"name":"captured","ro":["/usr"]}]}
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
        assert_eq!(session.sandbox_snapshots[0].ro, ["/usr"]);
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
    std::fs::remove_dir_all(manager.cfg_path().parent().unwrap()).unwrap();
}

#[tokio::test]
async fn host_with_clone_source_fails_before_persistence_or_allocation() {
    let cfg = Config {
        projects: vec![ProjectCfg {
            name: "repo".into(),
            dir: "/tmp".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let manager = crate::session::test_manager(cfg.clone());
    let item = LibraryItemCfg {
        name: "review".into(),
        project: "repo".into(),
        ..Default::default()
    };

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
    std::fs::remove_dir_all(manager.cfg_path().parent().unwrap()).unwrap();
}

#[tokio::test]
async fn host_persistence_failure_leaves_no_live_or_temporary_state() {
    let cfg = Config {
        projects: vec![ProjectCfg {
            name: "repo".into(),
            dir: "/tmp".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let manager = crate::session::test_manager(cfg.clone());
    let item = LibraryItemCfg {
        name: "review".into(),
        project: "repo".into(),
        ..Default::default()
    };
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
        projects: vec![ProjectCfg {
            name: "repo".into(),
            dir: "/tmp".into(),
            ..Default::default()
        }],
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
    std::fs::remove_dir_all(manager.cfg_path().parent().unwrap()).unwrap();
}

#[tokio::test]
async fn invalid_temporary_clone_settings_do_not_allocate_a_project() {
    let cfg = Config {
        projects: vec![ProjectCfg {
            name: "repo".into(),
            dir: "/tmp".into(),
            ..Default::default()
        }],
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
    std::fs::remove_dir_all(manager.cfg_path().parent().unwrap()).unwrap();
}

#[tokio::test]
async fn persistent_host_errand_saves_tab_and_live_metadata() {
    let cfg = Config {
        projects: vec![ProjectCfg {
            name: "repo".into(),
            dir: "/tmp".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let manager = crate::session::test_manager(cfg.clone());
    let item = LibraryItemCfg {
        name: "shell".into(),
        project: "repo".into(),
        ..Default::default()
    };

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
    std::fs::remove_dir_all(manager.cfg_path().parent().unwrap()).unwrap();
}

#[tokio::test]
async fn fresh_errands_do_not_inherit_the_source_worktree() {
    let cfg = Config {
        projects: vec![ProjectCfg {
            name: "repo".into(),
            dir: "/tmp".into(),
            ..Default::default()
        }],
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
        let allocate = || manager.allocate_errand(&cfg, &request, "", true, "");
        let ErrandAllocation::New(slot) = allocate().await.unwrap() else { panic!("new slot") };
        let name = slot.name.clone();
        let project = slot.project.clone();
        assert!(manager.live.read().await.is_empty());
        let temp = manager.temp.write().await;
        let mut publish = Box::pin(manager.publish_errand(PreparedErrand {
            session: SessionCfg { name: name.clone(), project: project.clone(), ..Default::default() },
            slot: *slot,
            context: LaunchContext::default(),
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
        let ErrandAllocation::New(slot) = allocate().await.unwrap() else { panic!("retry slot") };
        assert_eq!(slot.name, name);
        assert_eq!(slot.project, project);
        manager.publish_errand(PreparedErrand {
            session: SessionCfg { name: name.clone(), project: project.clone(), ..Default::default() },
            slot: *slot,
            context: LaunchContext::default(),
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
    // A pane without a live row, for example after a failed adoption.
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
            let ErrandAllocation::New(slot) = manager
                .allocate_errand(&cfg, &request, "", true, "")
                .await
                .unwrap()
            else {
                panic!("new slot");
            };
            assert_eq!(slot.name, "run-2");
        })
        .await;
}
