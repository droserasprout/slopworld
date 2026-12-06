use super::recovered_worker_cfg;
use crate::config::{Config, SessionCfg};

#[test]
fn recovered_worker_does_not_invent_settings_from_its_parent() {
    let cfg = Config {
        sessions: vec![SessionCfg {
            name: "parent".into(),
            project: "repo".into(),
            command: "codex".into(),
            sandbox: vec!["gpu".into()],
            ..Default::default()
        }],
        ..Default::default()
    };
    let worker = recovered_worker_cfg(
        &cfg,
        "parent-worker",
        &crate::tmux::WorkerMetadata {
            session: None,
            project: Some("repo".into()),
            worktree: Some("worker-worktree".into()),
            parent: "parent".into(),
            task_id: "task-7".into(),
            durable: false,
            state_id: Some("1111111111114111".into()),
        },
    );

    assert!(worker.is_none());
}

#[test]
fn recovered_activity_is_kept_only_for_durable_workers() {
    use super::{AdoptionDecision, AdoptionIdentity, AdoptionProbe, SessionRuntime, State};

    let cfg = Config::default();
    for durable in [false, true] {
        let metadata = crate::tmux::WorkerMetadata {
            session: Some(Box::new(SessionCfg::default())),
            project: None,
            worktree: None,
            parent: "parent".into(),
            task_id: "task-7".into(),
            durable,
            state_id: Some("1111111111114111".into()),
        };
        let decision = AdoptionDecision {
            identity: AdoptionIdentity::Worker {
                session: Box::new(recovered_worker_cfg(&cfg, "worker", &metadata).unwrap()),
                lifetime: if durable {
                    crate::session::AgentLifetime::Durable
                } else {
                    crate::session::AgentLifetime::Temporary
                },
            },
            probe: AdoptionProbe {
                temporary_session: None,
                name: "worker".into(),
                worker: Some(metadata),
                saved_host: None,
                host: false,
                tmux_host: None,
                activity: None,
                current_path: None,
                agent_state: None,
                reader: None,
            },
            host_project: String::new(),
            host_path: String::new(),
            activity: Some(crate::activity::Activity {
                state: State::Idle,
                state_since: 123,
            }),
        };
        let live = SessionRuntime::new_adopted_live(&cfg, &decision);
        assert_eq!(!live.role.is_durable_agent(), !durable);
        if durable {
            assert_eq!(live.state, State::Idle);
            assert_eq!(live.state_since, 123);
            assert_eq!(live.last_change, 0);
        } else {
            assert_eq!(live.state, State::Working);
            assert!(live.state_since > 123);
            assert_eq!(live.last_change, live.state_since);
        }
    }
}

#[tokio::test]
async fn reconciliation_keeps_attached_worker_identity_without_reprobing_tmux_metadata() {
    use super::*;
    let socket = crate::test_support::TmuxSocket::new();
    let session = SessionCfg {
        name: "worker".into(),
        worker: true,
        parent: "parent".into(),
        task_id: "task".into(),
        ..Default::default()
    };
    let cfg = Config {
        sessions: vec![session.clone()],
        ..Default::default()
    };
    let manager = crate::session::test_manager_with_socket(cfg.clone(), socket.path.clone());
    manager
        .tmux
        .spawn(
            "worker",
            "/tmp",
            120,
            34,
            &["sleep".into(), "60".into()],
            false,
        )
        .await
        .unwrap();
    // Metadata is a recovery source; an attached reader already owns live identity.
    let stale_identity = crate::storage_id::draft_identity();
    manager
        .tmux
        .set_worker_metadata("worker", "parent", "task", true, &stale_identity)
        .await
        .unwrap();
    manager
        .tmux
        .set_worker_worktree("worker", "stale-project", "stale-worktree")
        .await
        .unwrap();
    let mut row = Live::new(session.clone(), TitleCapture::default());
    row.capture.emu = Some(Arc::new(Mutex::new(crate::emu::SessionEmu::new(120, 34))));
    manager.live.write().await.insert("worker".into(), row);
    for _ in 0..3 {
        assert!(
            !manager
                .session_operation(manager.adopt_orphans(&cfg))
                .await
                .unwrap()
        );
        let live = manager.live.read().await;
        assert_eq!(live["worker"].cfg.state_id, session.state_id);
        assert_eq!(live["worker"].cfg.project, session.project);
        assert_eq!(live["worker"].cfg.worktree, session.worktree);
    }
}

#[tokio::test]
async fn recovering_worker_without_current_metadata_retires_the_pane() {
    use super::*;
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let socket = crate::test_support::TmuxSocket::new();
    let cfg = Config::default();
    let manager = crate::session::test_manager_with_socket(cfg.clone(), socket.path.clone());
    manager
        .tmux
        .spawn(
            "worker",
            "/tmp",
            120,
            34,
            &["sleep".into(), "60".into()],
            false,
        )
        .await
        .unwrap();
    manager
        .tmux
        .set_worker_metadata("worker", "parent", "task", false, "invalid-state")
        .await
        .unwrap();
    assert!(
        !manager
            .session_operation(manager.adopt_orphans(&cfg))
            .await
            .unwrap()
    );
    assert!(!manager.tmux.exists("worker").await);
    assert!(!manager.live.read().await.contains_key("worker"));
}

#[test]
fn recovered_worker_prefers_its_saved_settings_and_oneshot_snapshot() {
    let snapshot = SessionCfg {
        name: "worker".into(),
        command: "worker-command".into(),
        sandbox: vec!["worker-preset".into()],
        state_id: "1111111111111111".into(),
        ..Default::default()
    };
    let metadata = crate::tmux::WorkerMetadata {
        session: Some(Box::new(snapshot.clone())),
        project: None,
        worktree: None,
        parent: "parent".into(),
        task_id: "task".into(),
        durable: false,
        state_id: Some(snapshot.state_id.clone()),
    };
    let mut cfg = Config::default();
    let recovered = recovered_worker_cfg(&cfg, "worker", &metadata).unwrap();
    assert_eq!(recovered.command, "worker-command");
    assert_eq!(recovered.sandbox, ["worker-preset"]);
    let mut saved = snapshot;
    saved.command = "saved-command".into();
    cfg.sessions.push(saved);
    assert_eq!(
        recovered_worker_cfg(&cfg, "worker", &metadata)
            .unwrap()
            .command,
        "saved-command"
    );
}

#[tokio::test]
async fn surviving_worker_cannot_replace_a_different_saved_identity() {
    use super::*;
    let socket = crate::test_support::TmuxSocket::new();
    let saved = SessionCfg {
        name: "worker".into(),
        worker: true,
        state_id: "2222222222222222".into(),
        autostart: false,
        ..Default::default()
    };
    let mut cfg = Config {
        sessions: vec![saved.clone()],
        ..Default::default()
    };
    cfg.settings.daemon.token = "root".into();
    let manager = crate::session::test_manager_with_socket(cfg.clone(), socket.path.clone());
    manager
        .tmux
        .spawn(
            "worker",
            "/tmp",
            80,
            24,
            &["sleep".into(), "60".into()],
            false,
        )
        .await
        .unwrap();
    manager
        .tmux
        .set_worker_metadata("worker", "parent", "task", true, "1111111111111111")
        .await
        .unwrap();
    manager
        .live
        .write()
        .await
        .insert("worker".into(), Live::new(saved, TitleCapture::default()));
    let token = manager
        .config_authority
        .grants_for_test()
        .write()
        .await
        .mint(crate::credentials::AgentCredential {
            grantor: "worker".into(),
            sessions: ["worker".into()].into(),
            level: crate::credentials::Level::Rw,
            revoked: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        });
    assert!(
        manager
            .config_authority
            .resolve_cap(Some(&token))
            .await
            .is_some()
    );
    manager
        .session_operation(manager.adopt_orphans(&cfg))
        .await
        .unwrap();
    assert!(
        manager
            .config_authority
            .resolve_cap(Some(&token))
            .await
            .is_none()
    );
    assert!(!manager.tmux.exists("worker").await);
    let live = manager.live.read().await;
    assert_eq!(live["worker"].cfg.state_id, "2222222222222222");
    assert!(live["worker"].capture.emu.is_none());
}

#[tokio::test]
async fn surviving_agent_pane_cannot_be_adopted_by_a_different_durable_identity() {
    use super::*;
    let socket = crate::test_support::TmuxSocket::new();
    let cfg = Config {
        sessions: vec![SessionCfg {
            name: "foo".into(),
            state_id: "2222222222222222".into(),
            autostart: false,
            ..Default::default()
        }],
        ..Default::default()
    };
    let manager = crate::session::test_manager_with_socket(cfg.clone(), socket.path.clone());
    for (launched, adopted) in [(Some("1111111111111111"), false), (None, true)] {
        manager
            .tmux
            .spawn("foo", "/tmp", 80, 24, &["sleep".into(), "60".into()], false)
            .await
            .unwrap();
        if let Some(state_id) = launched {
            manager
                .tmux
                .set_agent_state_id("foo", state_id)
                .await
                .unwrap();
        }
        manager.live.write().await.clear();
        manager
            .session_operation(manager.adopt_orphans(&cfg))
            .await
            .unwrap();
        // Panes launched before the marker existed keep their old adoption.
        assert_eq!(manager.tmux.exists("foo").await, adopted, "{launched:?}");
    }
}

#[tokio::test]
async fn surviving_host_cannot_be_adopted_as_a_configured_agent_at_startup() {
    use super::*;
    let socket = crate::test_support::TmuxSocket::new();
    let cfg = Config {
        sessions: vec![SessionCfg {
            name: "reused".into(),
            autostart: false,
            ..Default::default()
        }],
        ..Default::default()
    };
    let manager = crate::session::test_manager_with_socket(cfg, socket.path.clone());
    manager
        .tmux
        .spawn(
            "reused",
            "/tmp",
            80,
            24,
            &["sleep".into(), "60".into()],
            true,
        )
        .await
        .unwrap();
    assert!(manager.live.read().await.is_empty());
    assert!(manager.tmux.is_host("reused").await);
    manager.sync_from_config().await;
    assert!(!manager.tmux.exists("reused").await);
    let live = manager.live.read().await;
    assert!(!live["reused"].role.is_host());
    assert!(live["reused"].capture.emu.is_none());
}

#[tokio::test]
async fn adopted_host_views_only_group_under_configured_projects() {
    use super::*;
    let socket = crate::test_support::TmuxSocket::new();
    let cfg = Config {
        projects: vec![ProjectCfg {
            name: "repo".into(),
            dir: "/tmp".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let manager = crate::session::test_manager_with_socket(cfg, socket.path.clone());
    // The surviving loose shell carries the name of its old in-memory project.
    for (name, project) in [("loose", "loose"), ("scoped", "repo")] {
        manager
            .tmux
            .spawn(name, "/tmp", 80, 24, &["cat".into()], true)
            .await
            .unwrap();
        manager
            .tmux
            .set_host_metadata(name, project, "/tmp")
            .await
            .unwrap();
    }
    manager.sync_from_config().await;

    assert_eq!(manager.live.read().await["loose"].cfg.project, "loose");
    let views = manager.views().await;
    assert_eq!(views[0].project, "");
    assert_eq!(views[0].dir, "/tmp");
    assert_eq!(views[1].project, "repo");
}

#[test]
fn adoption_restores_reader_context_without_putting_it_in_agent_configuration() {
    use super::*;
    let metadata = crate::tmux::ReaderMetadata {
        intent: "view".into(),
        label: "custom label".into(),
        original_label: "file.rs".into(),
        project: "repo".into(),
        worktree: "checkout".into(),
        path: "/tmp/file.rs".into(),
        key: "key".into(),
        scope: "scope".into(),
        pinned: true,
        line: 19,
    };
    let decision = AdoptionDecision {
        probe: AdoptionProbe {
            temporary_session: None,
            name: "reader".into(),
            worker: None,
            saved_host: None,
            host: true,
            tmux_host: None,
            activity: None,
            current_path: None,
            agent_state: None,
            reader: Some(metadata.clone()),
        },
        identity: AdoptionIdentity::Host(SessionRole::HostAction),
        host_project: String::new(),
        host_path: "/tmp".into(),
        activity: None,
    };
    let cfg = Config::default();
    let row = SessionRuntime::new_adopted_live(&cfg, &decision);
    assert_eq!(row.launch, LaunchContext::from(&metadata));
    assert_eq!(row.cfg.label.as_deref(), Some("custom label"));
    assert_eq!(row.cfg.project, "repo");
    assert_eq!(row.cfg.worktree, "checkout");
    assert_eq!(row.role, SessionRole::HostAction);
    assert!(cfg.sessions.is_empty() && cfg.host_terminals.is_empty());
    let worker_decision = AdoptionDecision {
        identity: AdoptionIdentity::Worker {
            session: Box::new(SessionCfg::default()),
            lifetime: AgentLifetime::Temporary,
        },
        ..decision
    };
    let worker = SessionRuntime::new_adopted_live(&cfg, &worker_decision);
    assert_eq!(
        worker.launch,
        LaunchContext::default(),
        "worker recovery must ignore stale reader metadata"
    );

    assert!(
        serde_json::to_value(&row.cfg)
            .unwrap()
            .get("reader_path")
            .is_none()
    );
}

#[test]
fn host_adoption_uses_saved_catalog_for_lifetime_and_never_restores_agent_activity() {
    use super::*;
    for (saved, expected) in [
        (false, SessionRole::HostAction),
        (true, SessionRole::HostShell),
    ] {
        let cfg = Config::default();
        let decision = SessionRuntime::decide_orphan(
            &cfg,
            AdoptionProbe {
                temporary_session: None,
                name: "host".into(),
                worker: None,
                host: true,
                saved_host: saved.then(|| crate::config::HostTerminalCfg {
                    name: "host".into(),
                    path: "/tmp".into(),
                    ..Default::default()
                }),
                tmux_host: Some(("repo".into(), "/tmp".into())),
                activity: Some(crate::activity::Activity {
                    state: State::Idle,
                    state_since: 123,
                }),
                current_path: None,
                agent_state: None,
                reader: None,
            },
            &crate::session::test_manager(cfg.clone()).activity_cache,
        );
        let row = SessionRuntime::new_adopted_live(&cfg, &decision);
        assert_eq!(row.role, expected);
        assert_eq!(row.host_path, "/tmp");
        assert_eq!(row.state, State::Working);
        assert_ne!(row.state_since, 123);
    }
}

#[test]
fn worker_recovery_replaces_stale_host_role_and_directory() {
    use super::*;
    let cfg = Config::default();
    let manager = crate::session::test_manager(cfg.clone());
    for (durable, lifetime) in [
        (false, AgentLifetime::Temporary),
        (true, AgentLifetime::Durable),
    ] {
        let metadata = crate::tmux::WorkerMetadata {
            session: Some(Box::new(SessionCfg::default())),
            project: None,
            worktree: None,
            parent: "parent".into(),
            task_id: "task".into(),
            durable,
            state_id: Some("1111111111114111".into()),
        };
        let decision = SessionRuntime::decide_orphan(
            &cfg,
            AdoptionProbe {
                temporary_session: None,
                name: "worker".into(),
                worker: Some(metadata),
                host: false,
                saved_host: Some(crate::config::HostTerminalCfg {
                    name: "worker".into(),
                    ..Default::default()
                }),
                tmux_host: None,
                activity: None,
                current_path: None,
                agent_state: None,
                reader: None,
            },
            &manager.activity_cache,
        );
        for stale in [SessionRole::HostShell, SessionRole::HostAction] {
            let mut row = Live::new(SessionCfg::default(), TitleCapture::default());
            row.role = stale;
            row.host_path = "/stale".into();
            manager.repair_adopted_live(&mut row, &decision);
            assert_eq!(row.role, SessionRole::Agent(lifetime));
            assert!(row.cfg.worker);
            assert_eq!(row.cfg.state_id, "1111111111114111");
            assert!(row.host_path.is_empty());
        }
    }
}

#[tokio::test]
async fn malformed_temporary_identity_is_not_adopted_or_deleted() {
    use super::*;
    let socket = crate::test_support::TmuxSocket::new();
    let manager = crate::session::test_manager_with_socket(Config::default(), socket.path.clone());
    manager
        .tmux
        .spawn(
            "temporary",
            "/tmp",
            80,
            24,
            &["sleep".into(), "60".into()],
            false,
        )
        .await
        .unwrap();
    let invalid = serde_json::to_string(&SessionCfg {
        name: "temporary".into(),
        state_id: "../escape".into(),
        ..Default::default()
    })
    .unwrap();
    for value in ["{", invalid.as_str()] {
        manager
            .tmux
            .set_option("temporary", "@slopworld_temporary_agent_config", value)
            .await
            .unwrap();
        manager.sync_from_config().await;
        assert!(!manager.live.read().await.contains_key("temporary"));
        assert!(manager.tmux.exists("temporary").await);
    }
}

#[tokio::test]
async fn existing_down_agent_restores_age_and_restarts_only_working_decay() {
    use super::*;
    let manager = crate::session::test_manager(Config::default());
    for state in [State::Working, State::Idle] {
        let mut row = Live::new(SessionCfg::default(), TitleCapture::default());
        row.role = SessionRole::Agent(AgentLifetime::Durable);
        row.state = State::Down;
        let now = tokio::time::Instant::now();
        manager.restore_activity(
            &mut row,
            Some(crate::activity::Activity {
                state,
                state_since: 123,
            }),
        );
        assert_eq!(row.state, state);
        assert_eq!(row.state_since, 123);
        if state == State::Working {
            assert!(row.last_change > 123);
            assert!(row.activity_at.unwrap() >= now);
            assert!(row.activity_at.unwrap() <= tokio::time::Instant::now());
        } else {
            assert_eq!(row.last_change, 0);
            assert_eq!(row.activity_at, None);
        }
        let activity_at = row.activity_at;
        manager.restore_activity(
            &mut row,
            Some(crate::activity::Activity {
                state: State::Idle,
                state_since: 456,
            }),
        );
        assert_eq!(row.state, state);
        assert_eq!(row.state_since, 123);
        assert_eq!(row.activity_at, activity_at);
    }
    for role in [
        SessionRole::HostShell,
        SessionRole::HostAction,
        SessionRole::Agent(AgentLifetime::Temporary),
    ] {
        let mut row = Live::new(SessionCfg::default(), TitleCapture::default());
        row.role = role;
        row.state = State::Down;
        row.state_since = 789;
        manager.restore_activity(
            &mut row,
            Some(crate::activity::Activity {
                state: State::Working,
                state_since: 123,
            }),
        );
        assert_eq!(row.state, State::Down);
        assert_eq!(row.state_since, 789);
    }
}

#[tokio::test]
async fn failed_conflicting_pane_retirement_preserves_identity_and_revokes_grants() {
    use super::*;
    use crate::credentials::Level;
    for host in [true, false] {
        let socket = crate::test_support::TmuxSocket::new();
        let cfg = Config {
            sessions: vec![SessionCfg {
                name: "reused".into(),
                state_id: "1111111111111111".into(),
                autostart: false,
                ..Default::default()
            }],
            ..Default::default()
        };
        let manager = crate::session::test_manager_with_socket(cfg, socket.path.clone());
        let token = manager
            .mint_grant("reused".into(), vec!["reused".into()], Level::Rw)
            .await
            .unwrap();
        let cap = manager
            .config_authority
            .resolve_cap(Some(&token))
            .await
            .unwrap();
        manager
            .tmux
            .spawn(
                "reused",
                "/tmp",
                80,
                24,
                &["sleep".into(), "60".into()],
                host,
            )
            .await
            .unwrap();
        if !host {
            manager
                .tmux
                .set_temporary_agent_config(
                    "reused",
                    &SessionCfg {
                        name: "reused".into(),
                        state_id: "2222222222222222".into(),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
        }
        manager.tmux.fail_next_kill_for_test();
        manager.sync_from_config().await;
        assert!(manager.tmux.exists("reused").await);
        assert!(!cap.is_valid());
        assert!(!manager.cap_ok(&cap, "reused", Level::Ro).await);
        assert!(
            manager
                .config_authority
                .resolve_cap(Some(&token))
                .await
                .is_none()
        );
        {
            let live = manager.live.read().await;
            let row = &live["reused"];
            assert_eq!(row.role.is_host(), host);
            assert_ne!(row.cfg.state_id, "1111111111111111");
            if !host {
                assert_eq!(row.cfg.state_id, "2222222222222222");
            }
            assert!(row.capture.emu.is_none());
        }
        // The fault is one-shot: another reconciliation can retire the conflict.
        manager.sync_from_config().await;
        assert!(!manager.tmux.exists("reused").await);
    }
}

#[test]
fn temporary_worker_recovery_keeps_captured_relationship_and_delegation_policy() {
    let mut child = SessionCfg {
        name: "child".into(),
        state_id: "2222222222222222".into(),
        worker: true,
        parent: "parent".into(),
        parent_id: "1111111111111111".into(),
        ..Default::default()
    };
    child.workers.enabled = false;
    let snapshot: SessionCfg =
        serde_json::from_str(&serde_json::to_string(&child).unwrap()).unwrap();
    let metadata = crate::tmux::WorkerMetadata {
        session: Some(Box::new(snapshot)),
        parent: "parent".into(),
        task_id: "task".into(),
        durable: false,
        state_id: Some(child.state_id.clone()),
        project: None,
        worktree: None,
    };
    let recovered = recovered_worker_cfg(&Config::default(), "child", &metadata).unwrap();
    assert_eq!(recovered.parent_id, child.parent_id);
    assert_eq!(recovered.workers, child.workers);
    assert!(recovered.daemon_token.is_none());
}

#[test]
fn recovered_worker_normalizes_identity_without_mutating_saved_or_snapshot_settings() {
    let saved = SessionCfg {
        name: "worker".into(),
        command: "saved-command".into(),
        project: "saved-project".into(),
        autostart: true,
        auto_resume: true,
        daemon_token: Some("old-credential".into()),
        ..Default::default()
    };
    let snapshot = SessionCfg {
        command: "snapshot-command".into(),
        ..saved.clone()
    };
    let cfg = Config {
        sessions: vec![saved.clone()],
        ..Default::default()
    };
    for matching_saved in [true, false] {
        let state_id = if matching_saved {
            saved.state_id.clone()
        } else {
            crate::storage_id::draft_identity()
        };
        let metadata = crate::tmux::WorkerMetadata {
            session: Some(Box::new(snapshot.clone())),
            project: Some("captured-project".into()),
            worktree: None,
            parent: "captured-parent".into(),
            task_id: "captured-task".into(),
            durable: true,
            state_id: Some(state_id.clone()),
        };
        for _ in 0..2 {
            let recovered = recovered_worker_cfg(&cfg, "worker", &metadata).unwrap();
            assert_eq!(
                recovered.command,
                if matching_saved {
                    "saved-command"
                } else {
                    "snapshot-command"
                }
            );
            assert_eq!(recovered.state_id, state_id);
            assert_eq!(recovered.project, "captured-project");
            assert!(recovered.worktree.is_empty());
            assert!(recovered.worker);
            assert_eq!(recovered.parent, "captured-parent");
            assert_eq!(recovered.task_id, "captured-task");
            assert!(!recovered.autostart);
            assert!(!recovered.auto_resume);
            assert!(recovered.daemon_token.is_none());
        }
        assert!(metadata.session.as_ref().unwrap().daemon_token.is_some());
        assert!(cfg.sessions[0].autostart);
    }
}

#[tokio::test]
async fn failed_worker_metadata_query_cannot_resolve_as_host_or_partial_worker() {
    use super::*;
    let socket = crate::test_support::TmuxSocket::new();
    let manager = crate::session::test_manager_with_socket(Config::default(), socket.path.clone());
    manager
        .tmux
        .spawn(
            "worker",
            "/tmp",
            80,
            24,
            &["sleep".into(), "60".into()],
            true,
        )
        .await
        .unwrap();
    let session = SessionCfg {
        name: "worker".into(),
        project: "captured-project".into(),
        ..Default::default()
    };
    manager
        .tmux
        .set_worker_metadata("worker", "parent", "task", false, &session.state_id)
        .await
        .unwrap();
    manager
        .tmux
        .set_worker_config("worker", &session)
        .await
        .unwrap();
    for option in [
        "@slopworld_worker",
        "@slopworld-worker-config",
        "@slopworld-worker-project",
        "@slopworld-worker-worktree",
        "@slopworld_worker_parent",
        "@slopworld_worker_task",
        "@slopworld_worker_durable",
        "@slopworld_worker_state",
    ] {
        manager.tmux.fail_next_option_query_for_test(option);
        assert!(
            manager
                .session_operation(manager.adopt_orphans(&Config::default()))
                .await
                .is_err(),
            "failed {option} query was treated as usable recovery metadata"
        );
        assert!(
            manager.tmux.exists("worker").await,
            "failed probing must preserve the pane"
        );
        assert!(manager.live.read().await.is_empty());
        let retry = manager
            .probe_orphan(&Config::default(), "worker".into())
            .await
            .unwrap();
        assert!(retry.worker.is_some());
        assert!(!retry.host);
        let decision =
            SessionRuntime::decide_orphan(&Config::default(), retry, &manager.activity_cache);
        let row = SessionRuntime::new_adopted_live(&Config::default(), &decision);
        assert_eq!(
            row.cfg.project, "captured-project",
            "missing optional project must preserve the captured configuration"
        );
        assert_eq!(row.cfg.state_id, session.state_id);
    }
}

#[tokio::test]
async fn successfully_read_worker_metadata_with_missing_relationship_retires_the_pane() {
    use super::*;
    for option in ["@slopworld_worker_parent", "@slopworld_worker_task"] {
        let socket = crate::test_support::TmuxSocket::new();
        let manager =
            crate::session::test_manager_with_socket(Config::default(), socket.path.clone());
        manager
            .tmux
            .spawn(
                "worker",
                "/tmp",
                80,
                24,
                &["sleep".into(), "60".into()],
                false,
            )
            .await
            .unwrap();
        let session = SessionCfg {
            name: "worker".into(),
            ..Default::default()
        };
        manager
            .tmux
            .set_worker_config("worker", &session)
            .await
            .unwrap();
        manager
            .tmux
            .set_worker_metadata("worker", "parent", "task", false, &session.state_id)
            .await
            .unwrap();
        manager
            .tmux
            .set_option("worker", option, " ")
            .await
            .unwrap();
        assert!(
            !manager
                .session_operation(manager.adopt_orphans(&Config::default()))
                .await
                .unwrap()
        );
        assert!(!manager.tmux.exists("worker").await);
        assert!(manager.live.read().await.is_empty());
    }
}
