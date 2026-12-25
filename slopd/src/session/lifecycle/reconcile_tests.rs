use super::*;
use crate::session::{AgentLifetime, SessionRole};

#[tokio::test]
async fn cancelling_batch_cleanup_aborts_all_removed_readers() {
    let manager = crate::session::test_manager(Config::default());
    let mut completions = Vec::new();
    for name in ["first", "second"] {
        let (done, completion) = tokio::sync::oneshot::channel::<()>();
        let mut live = Live::new(SessionCfg::named(name));
        live.capture.reader = Some(tokio::spawn(async move {
            let _done = done;
            std::future::pending::<()>().await;
        }));
        manager.live.write().await.insert(name.into(), live);
        completions.push(completion);
    }

    // Keep cleanup from completing even if tmux activity clearing returns immediately.
    let _temp = manager.temp.write().await;
    let cfg = Config::default();
    let mut pruning = Box::pin(manager.prune_removed(&cfg));
    assert!(futures::poll!(pruning.as_mut()).is_pending());
    assert!(manager.live.read().await.is_empty());
    drop(pruning);

    for completion in completions {
        assert!(
            tokio::time::timeout(Duration::from_secs(20), completion)
                .await
                .expect("removed reader survived cancellation of batch cleanup")
                .is_err()
        );
    }
}

#[tokio::test]
async fn host_catalog_refresh_preserves_existing_non_host_identity() {
    let mut cfg = Config {
        host_terminals: ["shell", "worker"]
            .into_iter()
            .map(|name| crate::config::HostTerminalCfg {
                name: name.into(),
                label: Some("saved label".into()),
                path: "/tmp".into(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let manager = crate::session::test_manager(cfg.clone());
    let worker = Live::new(SessionCfg {
        name: "worker".into(),
        worker: true,
        label: Some("worker label".into()),
        ..Default::default()
    });
    manager.live.write().await.insert("worker".into(), worker);

    manager.upsert_host_terminals(&cfg).await;
    cfg.host_terminals[0].label = Some("updated label".into());
    cfg.host_terminals[0].path = "/".into();
    manager.upsert_host_terminals(&cfg).await;

    let live = manager.live.read().await;
    let shell = &live["shell"];
    assert_eq!(shell.role, SessionRole::HostShell);
    assert_eq!(shell.cfg.label.as_deref(), Some("updated label"));
    assert_eq!(shell.host_path, "/");
    let worker = &live["worker"];
    assert!(worker.cfg.worker);
    assert_eq!(worker.role, SessionRole::Agent(AgentLifetime::Durable));
    assert_eq!(worker.cfg.label.as_deref(), Some("worker label"));
}

#[tokio::test]
async fn catalog_refresh_keeps_a_running_shells_live_path_ahead_of_its_record() {
    let cfg = Config {
        host_terminals: vec![crate::config::HostTerminalCfg {
            name: "shell".into(),
            path: "/saved".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let manager = crate::session::test_manager(cfg.clone());
    manager.upsert_host_terminals(&cfg).await;
    {
        let mut live = manager.live.write().await;
        let shell = live.get_mut("shell").unwrap();
        shell.state = State::Idle;
        shell.host_path = "/moved".into();
    }
    // An unrelated commit (agent edit, worker spawn) resyncs the catalog.
    manager.upsert_host_terminals(&cfg).await;
    assert_eq!(manager.live.read().await["shell"].host_path, "/moved");

    // A stopped shell restarts from its record.
    manager.live.write().await.get_mut("shell").unwrap().state = State::Down;
    manager.upsert_host_terminals(&cfg).await;
    assert_eq!(manager.live.read().await["shell"].host_path, "/saved");
}

#[tokio::test]
async fn configured_agent_never_inherits_a_former_host_row() {
    let session = SessionCfg::named("shell").with_state_id(crate::storage_id::draft_identity());
    let cfg = Config {
        sessions: vec![session.clone()],
        ..Default::default()
    };
    let manager = crate::session::test_manager(cfg.clone());
    let mut host = Live::new(SessionCfg::named("shell"));
    host.role = SessionRole::HostAction;
    manager.live.write().await.insert("shell".into(), host);
    {
        let live = manager.live.read().await;
        assert!(!keep_live_session(&cfg, "shell", &live["shell"]));
    }
    manager.upsert_sessions(&cfg).await;
    let live = manager.live.read().await;
    assert!(live["shell"].role.is_host());
    assert_ne!(live["shell"].cfg.state_id, session.state_id);
}

#[tokio::test]
async fn incompatible_identity_stays_attached_while_tmux_cannot_be_listed() {
    let socket = crate::test_support::TmuxSocket::new();
    let cfg = Config {
        sessions: vec![
            SessionCfg::named("shell").with_state_id(crate::storage_id::draft_identity()),
        ],
        ..Default::default()
    };
    let manager = crate::session::test_manager_with_socket(cfg.clone(), socket.path.clone());
    manager
        .tmux
        .spawn("shell", "/tmp", 80, 24, &["cat".into()], true)
        .await
        .unwrap();
    let mut host = Live::new(SessionCfg::named("shell"));
    host.role = SessionRole::HostAction;
    manager.live.write().await.insert("shell".into(), host);

    manager.tmux.fail_next_list_for_test();
    manager.prune_removed(&cfg).await;
    assert!(manager.live.read().await["shell"].role.is_host());
    assert!(manager.tmux.exists_checked("shell").await.unwrap());

    manager.prune_removed(&cfg).await;
    assert!(!manager.live.read().await.contains_key("shell"));
    assert!(!manager.tmux.exists_checked("shell").await.unwrap());
}

#[tokio::test]
async fn reconciliation_removes_unfinished_start_placeholders_and_adopts_running_agents() {
    let socket = crate::test_support::TmuxSocket::new();
    let stalled = SessionCfg::named("stalled").with_state_id(crate::storage_id::draft_identity());
    let running = SessionCfg::named("running").with_state_id(crate::storage_id::draft_identity());
    let cfg = Config {
        sessions: vec![stalled.clone(), running.clone()],
        ..Default::default()
    };
    let manager = crate::session::test_manager_with_socket(cfg, socket.path.clone());
    // "stalled": a daemon died after writing its metadata, before launching its command.
    let placeholder = crate::tmux::PLACEHOLDER_ARGV.map(String::from);
    manager
        .tmux
        .spawn("stalled", "/tmp", 80, 24, &placeholder, false)
        .await
        .unwrap();
    manager
        .tmux
        .set_agent_state_id("stalled", &stalled.state_id)
        .await
        .unwrap();
    manager.tmux.spawn_sleeping("running", "60").await.unwrap();
    manager
        .tmux
        .set_agent_state_id("running", &running.state_id)
        .await
        .unwrap();

    manager.sync_from_config().await;

    assert!(!manager.tmux.exists_checked("stalled").await.unwrap());
    assert!(manager.tmux.exists_checked("running").await.unwrap());
    let live = manager.live.read().await;
    assert_eq!(live["stalled"].state, State::Down);
    assert!(live["stalled"].capture.emu.is_none());
    assert!(live["running"].capture.emu.is_some());
}
