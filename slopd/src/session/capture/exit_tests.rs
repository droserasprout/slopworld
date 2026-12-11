use super::*;
use crate::application::launch::Launches;
use crate::session::SessionRole;

#[tokio::test]
async fn maintenance_recovers_reader_after_unavailable_status_without_config_change() {
    let socket = crate::test_support::TmuxSocket::new();
    let manager = crate::session::test_manager_with_socket(Config::default(), socket.path.clone());
    let (session, task) = task_owned_session(&manager).await;
    let token = Arc::new(());
    let mut live = Live::new(session);
    live.set_state(State::Working);
    live.capture.reader_token = Some(token.clone());
    live.capture.emu = Some(Arc::new(Mutex::new(SessionEmu::new(80, 24))));
    manager.live.write().await.insert("worker".into(), live);
    manager.reader_ended("worker".into(), token).await;
    manager
        .tmux
        .spawn(
            "worker",
            "/tmp",
            80,
            24,
            &["sleep".into(), "2147483647".into()],
            false,
        )
        .await
        .unwrap();

    // Maintenance must retry without a config edit or an explicit spawn_reader call.
    let recovered = tokio::time::timeout(Duration::from_secs(6), async {
        loop {
            manager.retick().await;
            if manager.live.read().await["worker"].capture.emu.is_some() {
                break;
            }
            tokio::time::sleep(manager.maintenance_delay().await).await;
        }
    })
    .await;
    let status = manager
        .task_store()
        .task_for_async(crate::tasks::HOST, &task.id)
        .await
        .unwrap()
        .unwrap()
        .status;
    manager.stop("worker").await.unwrap();
    assert!(
        recovered.is_ok(),
        "maintenance never retried the disconnected reader"
    );
    assert_eq!(status, crate::tasks::Status::Queued);
}

async fn task_owned_session(manager: &SessionRuntime) -> (SessionCfg, crate::tasks::Task) {
    task_owned_session_with_durability(manager, true).await
}

async fn task_owned_session_with_durability(
    manager: &SessionRuntime,
    durable: bool,
) -> (SessionCfg, crate::tasks::Task) {
    let mut session = SessionCfg {
        name: "worker".into(),
        worker: true,
        ..Default::default()
    };
    let task = manager
        .create_task_owned(
            crate::tasks::Participant {
                name: crate::tasks::HOST.into(),
                identity: crate::tasks::HOST.into(),
            },
            crate::tasks::Participant {
                name: session.name.clone(),
                identity: session.state_id.clone(),
            },
            "review".into(),
            Some(crate::tasks::WorkerTask {
                session: session.name.clone(),
                parent: crate::tasks::HOST.into(),
                durable,
            }),
        )
        .await
        .unwrap();
    session.task_id = task.id.clone();
    (session, task)
}

#[tokio::test]
async fn repeated_unavailable_status_schedules_a_bounded_retry_and_stop_cancels_it() {
    let socket = crate::test_support::TmuxSocket::new();
    let manager = crate::session::test_manager_with_socket(Config::default(), socket.path.clone());
    let (session, task) = task_owned_session(&manager).await;
    let mut live = Live::new(session);
    live.state = State::Working;
    live.capture.retry_at = Some(Instant::now());
    manager.live.write().await.insert("worker".into(), live);
    for _ in 0..2 {
        manager.retry_capture_if_due().await;
        let due = manager.live.read().await["worker"]
            .capture
            .retry_at
            .unwrap();
        assert!(due > Instant::now());
        manager.retry_capture_if_due().await;
        assert_eq!(
            manager.live.read().await["worker"].capture.retry_at,
            Some(due)
        );
        assert_eq!(
            manager
                .task_store()
                .task_for_async(crate::tasks::HOST, &task.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            crate::tasks::Status::Queued
        );
        manager
            .live
            .write()
            .await
            .get_mut("worker")
            .unwrap()
            .capture
            .retry_at = Some(Instant::now());
    }
    manager.stop("worker").await.unwrap();
    manager.retry_capture_if_due().await;
    let live = manager.live.read().await;
    assert_eq!(live["worker"].state, State::Down);
    assert!(live["worker"].capture.retry_at.is_none());
    assert!(live["worker"].capture.reader_token.is_none());
}

#[tokio::test]
async fn retry_waiting_for_lifecycle_cannot_attach_to_a_replacement() {
    let socket = crate::test_support::TmuxSocket::new();
    let manager = crate::session::test_manager_with_socket(Config::default(), socket.path.clone());
    let mut live = Live::new(SessionCfg {
        name: "agent".into(),
        ..Default::default()
    });
    live.capture.retry_at = Some(Instant::now());
    manager.live.write().await.insert("agent".into(), live);
    let boundary = manager.session_boundary.write().await;
    let retry = manager.retry_capture_if_due();
    tokio::pin!(retry);
    assert!(futures::poll!(retry.as_mut()).is_pending());
    let replacement = Live::new(SessionCfg {
        name: "agent".into(),
        ..Default::default()
    });
    let identity = replacement.cfg.state_id.clone();
    manager
        .live
        .write()
        .await
        .insert("agent".into(), replacement);
    drop(boundary);
    retry.await;
    let live = manager.live.read().await;
    assert_eq!(live["agent"].cfg.state_id, identity);
    assert!(live["agent"].capture.retry_at.is_none());
    assert!(live["agent"].capture.reader_token.is_none());
}

#[tokio::test]
async fn failed_existing_attachment_releases_capture_and_allows_retry() {
    let socket = crate::test_support::TmuxSocket::new();
    let manager = crate::session::test_manager_with_socket(Config::default(), socket.path.clone());
    let (session, task) = task_owned_session(&manager).await;
    let mut live = Live::new(session);
    live.set_state(State::Working);
    live.process_running = true;
    let run = live.run_id;
    manager.live.write().await.insert("worker".into(), live);

    // Otherwise `tmux -C attach` forks a dying default server the spawn could hit.
    manager.tmux.ensure_server().await.unwrap();
    // No pane exists: the real tmux control handshake must fail, repeatedly,
    // without leaving an emulator that makes the next attempt skip attachment.
    for _ in 0..2 {
        manager
            .session_operation(manager.spawn_reader("worker"))
            .await
            .unwrap_err();
        let live = manager.live.read().await;
        let current = &live["worker"];
        assert!(current.capture.emu.is_none());
        assert!(current.capture.reader_token.is_none());
        assert!(current.capture.reader.is_none());
        assert_eq!(current.run_id, run);
        assert!(current.process_running);
        assert_eq!(current.state, State::Working);
    }
    manager
        .tmux
        .spawn(
            "worker",
            "/tmp",
            80,
            24,
            &["sleep".into(), "2147483647".into()],
            false,
        )
        .await
        .unwrap();
    manager
        .live
        .write()
        .await
        .get_mut("worker")
        .unwrap()
        .capture
        .retry_at = Some(Instant::now());
    manager.retick().await;
    assert!(manager.live.read().await["worker"].capture.emu.is_some());
    assert!(
        manager.live.read().await["worker"]
            .capture
            .retry_at
            .is_none()
    );
    assert_eq!(manager.live.read().await["worker"].run_id, run);
    assert_eq!(
        manager
            .task_store()
            .task_for_async(crate::tasks::HOST, &task.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        crate::tasks::Status::Queued
    );
    manager.stop("worker").await.unwrap();
}

#[tokio::test]
async fn unavailable_pane_status_releases_reader_without_failing_task_or_replacement() {
    let socket = crate::test_support::TmuxSocket::new();
    let manager = crate::session::test_manager_with_socket(Config::default(), socket.path.clone());
    let (session, task) = task_owned_session(&manager).await;
    let token = Arc::new(());
    let mut live = Live::new(session);
    live.set_state(State::Working);
    live.process_running = true;
    live.capture.reader_token = Some(token.clone());
    live.capture.emu = Some(Arc::new(Mutex::new(SessionEmu::new(80, 24))));
    let run = live.run_id;
    manager.live.write().await.insert("worker".into(), live);

    // With no server both the status query and checked listing fail. Neither
    // failure proves process exit, but the completed capture must be released.
    manager.reader_ended("worker".into(), token.clone()).await;
    {
        let live = manager.live.read().await;
        let current = &live["worker"];
        assert!(current.capture.emu.is_none());
        assert!(current.capture.reader_token.is_none());
        assert_eq!(current.run_id, run);
        assert!(current.process_running);
        assert_eq!(current.state, State::Working);
    }
    manager
        .tmux
        .spawn(
            "worker",
            "/tmp",
            80,
            24,
            &["sleep".into(), "2147483647".into()],
            false,
        )
        .await
        .unwrap();
    assert!(manager.spawn_reader("worker").await.unwrap());
    let replacement = manager.live.read().await["worker"]
        .capture
        .reader_token
        .clone()
        .unwrap();
    // Delayed or duplicate cleanup from the old reader cannot clear its replacement.
    assert!(!manager.release_completed_reader("worker", &token).await);
    manager.reader_ended("worker".into(), token).await;
    {
        let live = manager.live.read().await;
        assert!(reader_owned_by(&live["worker"], &replacement));
        assert!(live["worker"].capture.emu.is_some());
        assert!(live["worker"].capture.reader.is_some());
    }
    assert_eq!(
        manager
            .task_store()
            .task_for_async(crate::tasks::HOST, &task.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        crate::tasks::Status::Queued
    );
    manager.stop("worker").await.unwrap();
}

#[tokio::test]
async fn disconnected_reader_reattaches_without_failing_live_worker_task() {
    let root = std::env::temp_dir().join(format!("slopd-reader-recovery-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let manager = crate::session::test_manager_with_socket(
        Config::default(),
        root.join("socket").to_string_lossy().into_owned(),
    );
    manager
        .tmux
        .spawn(
            "worker",
            "/tmp",
            80,
            24,
            &[
                "bash".into(),
                "-c".into(),
                r"printf '\033[?2004hready> '; read -r unused".into(),
            ],
            false,
        )
        .await
        .unwrap();
    let (session, task) = task_owned_session(&manager).await;
    let token = Arc::new(());
    let mut live = Live::new(session);
    live.set_state(State::Working);
    live.process_running = true;
    live.capture.reader_token = Some(token.clone());
    live.capture.emu = Some(Arc::new(Mutex::new(SessionEmu::new(80, 24))));
    let run = live.run_id;
    manager.live.write().await.insert("worker".into(), live);
    manager.reader_ended("worker".into(), token).await;
    assert_eq!(
        manager
            .task_store()
            .task_for_async(crate::tasks::HOST, &task.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        crate::tasks::Status::Queued
    );
    {
        let live = manager.live.read().await;
        assert_eq!(live["worker"].run_id, run);
        assert!(live["worker"].capture.reader_token.is_some());
        assert!(live["worker"].capture.emu.is_some());
        assert_ne!(live["worker"].state, State::Down);
    }
    manager.stop("worker").await.unwrap();
    drop(
        tokio::process::Command::new("tmux")
            .args(["-S", root.join("socket").to_str().unwrap(), "kill-server"])
            .status()
            .await,
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn confirmed_worker_exit_preserves_private_evidence_and_task_exit_status() {
    use std::os::unix::fs::PermissionsExt;
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    let socket = root.join("socket");
    let manager = crate::session::test_manager_with_socket(
        Config::default(),
        socket.to_string_lossy().into_owned(),
    );
    manager
        .tmux
        .spawn(
            "worker",
            "/tmp",
            80,
            24,
            &["sleep".into(), "2147483647".into()],
            false,
        )
        .await
        .unwrap();
    manager.tmux.retain_exit("worker").await.unwrap();
    let (session, task) = task_owned_session(&manager).await;
    let exit_path = crate::sandbox::state_dir(&session)
        .unwrap()
        .join("exit.json");
    let token = Arc::new(());
    let mut live = Live::new(session);
    live.set_state(State::Working);
    live.process_running = true;
    live.capture.reader_token = Some(token.clone());
    manager.live.write().await.insert("worker".into(), live);
    manager
        .tmux
        .start_command(
            "worker",
            "/tmp",
            &[
                "bash".into(),
                "-c".into(),
                "printf 'fatal worker evidence'; exit 7".into(),
            ],
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if manager.tmux.pane_exit("worker").await.unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    manager.reader_ended("worker".into(), token.clone()).await;
    let record = std::fs::read(&exit_path).unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&record).unwrap();
    assert!(parsed["reason"].as_str().unwrap().contains("exit status 7"));
    assert_eq!(parsed["task_id"], task.id);
    assert!(
        parsed["screen"]
            .as_array()
            .unwrap()
            .iter()
            .any(|line| line.as_str().unwrap().contains("fatal worker evidence"))
    );
    assert_eq!(
        std::fs::metadata(&exit_path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let task = manager
        .task_store()
        .task_for_async(crate::tasks::HOST, &task.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(task.status, crate::tasks::Status::Failed);
    assert!(task.note.unwrap().contains("exit status 7"));
    assert_eq!(manager.live.read().await["worker"].state, State::Down);
    assert!(!manager.tmux.exists("worker").await);
    // A duplicate old reader completion must not rewrite the new run's evidence.
    manager.reader_ended("worker".into(), token).await;
    assert_eq!(std::fs::read(&exit_path).unwrap(), record);
    drop(
        tokio::process::Command::new("tmux")
            .args(["-S", socket.to_str().unwrap(), "kill-server"])
            .status()
            .await,
    );
}

#[tokio::test]
async fn an_exited_agent_drops_unread_launch_secrets() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    let socket = root.join("socket");
    let manager = crate::session::test_manager_with_socket(
        Config::default(),
        socket.to_string_lossy().into_owned(),
    );
    manager
        .tmux
        .spawn(
            "agent",
            "/tmp",
            80,
            24,
            &["sleep".into(), "2147483647".into()],
            false,
        )
        .await
        .unwrap();
    manager.tmux.retain_exit("agent").await.unwrap();
    let session = SessionCfg {
        name: "agent".into(),
        state_id: "exit-view".into(),
        ..Default::default()
    };
    let token = Arc::new(());
    let mut live = Live::new(session);
    live.set_state(State::Working);
    live.capture.reader_token = Some(token.clone());
    manager.live.write().await.insert("agent".into(), live);
    manager
        .tmux
        .start_command(
            "agent",
            "/tmp",
            &["sh".into(), "-c".into(), "echo boom; exit 3".into()],
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while manager.tmux.pane_exit("agent").await.unwrap().is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let launch_args = crate::sandbox::state_dir(&manager.live.read().await["agent"].cfg)
        .unwrap()
        .join("launch-args");
    std::fs::create_dir_all(launch_args.parent().unwrap()).unwrap();
    std::fs::write(&launch_args, "--setenv\0SLOPD_TOKEN\0stale\0").unwrap();
    manager.reader_ended("agent".into(), token.clone()).await;
    assert!(!launch_args.exists());

    assert_eq!(manager.live.read().await["agent"].state, State::Down);
    drop(
        tokio::process::Command::new("tmux")
            .args(["-S", socket.to_str().unwrap(), "kill-server"])
            .status()
            .await,
    );
}

#[tokio::test]
async fn adoption_finalizes_a_pane_that_exited_without_a_reader() {
    let Some(_root) = crate::test_support::isolated() else {
        return;
    };
    assert_adoption_finalizes_exited_pane(false).await;
}

#[tokio::test]
async fn maintenance_finalizes_an_exited_pane_after_adoption_attach_fails() {
    let Some(_root) = crate::test_support::isolated() else {
        return;
    };
    assert_adoption_finalizes_exited_pane(true).await;
}

async fn assert_adoption_finalizes_exited_pane(fail_attach: bool) {
    let socket = crate::test_support::TmuxSocket::new();
    let manager = crate::session::test_manager_with_socket(Config::default(), socket.path.clone());
    let (session, task) = task_owned_session(&manager).await;
    let exit_path = crate::sandbox::state_dir(&session)
        .unwrap()
        .join("exit.json");
    manager
        .tmux
        .spawn(
            "worker",
            "/tmp",
            80,
            24,
            &["sleep".into(), "2147483647".into()],
            false,
        )
        .await
        .unwrap();
    manager
        .tmux
        .set_worker_metadata(
            "worker",
            crate::tasks::HOST,
            &task.id,
            true,
            &session.state_id,
        )
        .await
        .unwrap();
    manager
        .tmux
        .set_worker_config("worker", &session)
        .await
        .unwrap();
    manager.tmux.retain_exit("worker").await.unwrap();
    manager
        .tmux
        .start_command(
            "worker",
            "/tmp",
            &[
                "bash".into(),
                "-c".into(),
                "printf 'offline exit evidence'; exit 9".into(),
            ],
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while manager.tmux.pane_exit("worker").await.unwrap().is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    // No reader was present for the death hook. Exercise the actual adoption
    // entry point, including maintenance recovery if attachment fails.
    if fail_attach {
        manager.tmux.fail_next_attach_for_test();
    }
    let cfg = Config::default();
    let adoption = manager.adopt_orphans(&cfg);
    manager.session_operation(adoption).await.unwrap();
    if fail_attach {
        let live = manager.live.read().await;
        assert_eq!(live["worker"].state, State::Working);
        assert!(live["worker"].capture.retry_at.is_some());
    }
    // This fixture has no daemon maintenance loop. Drive retries here so a
    // transient attachment/status failure cannot strand the retained pane.
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            manager.retick().await;
            if manager.live.read().await["worker"].state == State::Down {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(!manager.tmux.exists("worker").await);
    assert_eq!(
        manager
            .task_store()
            .task_for_async(crate::tasks::HOST, &task.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        crate::tasks::Status::Failed
    );
    let record: serde_json::Value =
        serde_json::from_slice(&std::fs::read(exit_path).unwrap()).unwrap();
    assert!(record["reason"].as_str().unwrap().contains("exit status 9"));
    assert!(
        record["screen"]
            .as_array()
            .unwrap()
            .iter()
            .any(|line| line.as_str().unwrap().contains("offline exit evidence"))
    );
}

#[tokio::test]
async fn host_reader_exit_removes_tab_without_explicit_stop() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    let project_dir = root.join("project");
    std::fs::create_dir_all(&project_dir).unwrap();
    let socket = crate::test_support::TmuxSocket::new();
    let cfg = Config {
        projects: vec![ProjectCfg {
            name: "repo".into(),
            dir: project_dir.to_string_lossy().into_owned(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let manager = crate::session::test_manager_with_socket(cfg, socket.path.clone());
    let item = LibraryItemCfg {
        name: "reader".into(),
        project: "repo".into(),
        kind: LibraryItemKind::Shell,
        host: true,
        command: Some("/bin/sh -c 'printf ready; read reply'".into()),
        ..Default::default()
    };
    let name = Launches::new(&crate::application::Application::from_runtime(&manager))
        .run_launch(crate::application::launch::library_launch(item, RunWhere::default()).unwrap())
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !manager
            .tmux
            .capture(&name, 0)
            .await
            .unwrap()
            .lines
            .iter()
            .any(|line| line.contains("ready"))
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let state_dir = crate::sandbox::state_dir(&manager.live.read().await[&name].cfg).unwrap();
    assert!(!state_dir.exists());
    manager
        .tmux
        .send_keys(&name, &["Enter".into()], false)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while manager.live.read().await.contains_key(&name) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("exited host reader tab must disappear");
    assert!(!state_dir.exists(), "host exit created private storage");
    assert!(!manager.tmux.exists(&name).await);
}

#[tokio::test]
async fn disappeared_host_panes_do_not_allocate_private_storage() {
    let Some(_root) = crate::test_support::isolated() else {
        return;
    };
    let socket = crate::test_support::TmuxSocket::new();
    let manager = crate::session::test_manager_with_socket(Config::default(), socket.path.clone());
    // Keep the server alive so a checked listing proves the host pane is absent.
    manager
        .tmux
        .spawn(
            "keeper",
            "/tmp",
            80,
            24,
            &["sleep".into(), "2147483647".into()],
            false,
        )
        .await
        .unwrap();
    for persistent in [false, true] {
        let session = SessionCfg {
            name: "host-tab".into(),
            ..Default::default()
        };
        let state_dir = crate::sandbox::state_dir(&session).unwrap();
        let token = Arc::new(());
        let mut live = Live::new(session);
        live.role = if persistent {
            SessionRole::HostShell
        } else {
            SessionRole::HostAction
        };
        live.process_running = true;
        live.set_state(State::Working);
        live.capture.reader_token = Some(token.clone());
        manager.live.write().await.insert("host-tab".into(), live);
        manager.reader_ended("host-tab".into(), token.clone()).await;
        manager.reader_ended("host-tab".into(), token).await;
        assert!(!state_dir.exists(), "host exit created private storage");
        let live = manager.live.read().await;
        if persistent {
            assert_eq!(live["host-tab"].state, State::Down);
            assert!(!live["host-tab"].process_running);
        } else {
            assert!(!live.contains_key("host-tab"));
        }
    }
}

#[tokio::test]
async fn a_vanished_pane_never_recovers_into_a_prefix_sibling() {
    let Some(_root) = crate::test_support::isolated() else {
        return;
    };
    let socket = crate::test_support::TmuxSocket::new();
    let manager = crate::session::test_manager_with_socket(Config::default(), socket.path.clone());
    manager
        .tmux
        .spawn(
            "host-tab-2",
            "/tmp",
            80,
            24,
            &["sleep".into(), "2147483647".into()],
            false,
        )
        .await
        .unwrap();
    let sibling = manager.tmux.pane_pid("host-tab-2").await.unwrap();
    let token = Arc::new(());
    let mut live = Live::new(SessionCfg {
        name: "host-tab".into(),
        ..Default::default()
    });
    live.role = SessionRole::HostShell;
    live.process_running = true;
    live.set_state(State::Working);
    live.capture.reader_token = Some(token.clone());
    manager.live.write().await.insert("host-tab".into(), live);

    manager.reader_ended("host-tab".into(), token).await;

    {
        let live = manager.live.read().await;
        assert_eq!(live["host-tab"].state, State::Down);
        assert!(!live["host-tab"].process_running);
        assert!(live["host-tab"].capture.reader.is_none());
    }
    assert_eq!(manager.tmux.pane_pid("host-tab-2").await, Some(sibling));
}

#[tokio::test]
async fn failed_exit_evidence_write_retains_pane_and_still_fails_task() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    let socket = root.join("socket");
    let manager = crate::session::test_manager_with_socket(
        Config::default(),
        socket.to_string_lossy().into_owned(),
    );
    manager
        .tmux
        .spawn(
            "worker",
            "/tmp",
            80,
            24,
            &["sleep".into(), "2147483647".into()],
            false,
        )
        .await
        .unwrap();
    manager.tmux.retain_exit("worker").await.unwrap();
    let (session, task) = task_owned_session(&manager).await;
    let exit_path = crate::sandbox::state_dir(&session)
        .unwrap()
        .join("exit.json");
    let token = Arc::new(());
    let mut live = Live::new(session);
    live.set_state(State::Working);
    live.process_running = true;
    live.capture.reader_token = Some(token.clone());
    manager.live.write().await.insert("worker".into(), live);
    manager
        .tmux
        .start_command(
            "worker",
            "/tmp",
            &[
                "bash".into(),
                "-c".into(),
                "printf 'fatal worker evidence'; exit 7".into(),
            ],
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if manager.tmux.pane_exit("worker").await.unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let fault = crate::paths::fail_writes(&exit_path);
    manager.reader_ended("worker".into(), token.clone()).await;
    assert!(!exit_path.exists());
    assert!(manager.tmux.exists("worker").await);
    assert!(
        manager
            .tmux
            .capture("worker", 200)
            .await
            .unwrap()
            .lines
            .iter()
            .any(|line| line.contains("fatal worker evidence"))
    );
    let task = manager
        .task_store()
        .task_for_async(crate::tasks::HOST, &task.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(task.status, crate::tasks::Status::Failed);
    assert!(task.note.unwrap().contains("exit status 7"));
    assert_eq!(manager.live.read().await["worker"].state, State::Down);
    let run_id = manager.live.read().await["worker"].run_id;
    drop(fault);
    // A repeated completion cannot discard the retained evidence after ownership retires.
    manager.reader_ended("worker".into(), token).await;
    assert!(manager.tmux.exists("worker").await);
    assert!(!exit_path.exists());
    assert_eq!(manager.live.read().await["worker"].run_id, run_id);
    drop(
        tokio::process::Command::new("tmux")
            .args(["-S", socket.to_str().unwrap(), "kill-server"])
            .status()
            .await,
    );
}

#[tokio::test]
async fn one_shot_exit_retries_task_write_after_live_row_and_private_state_are_removed() {
    use crate::session::AgentLifetime;
    let manager = crate::session::test_manager(Config::default());
    manager.tmux.ensure_server().await.unwrap();
    let (session, task) = task_owned_session_with_durability(&manager, false).await;
    let private = crate::sandbox::state_dir(&session).unwrap();
    let token = Arc::new(());
    let mut live = Live::new(session);
    live.role = SessionRole::Agent(AgentLifetime::Temporary);
    live.capture.reader_token = Some(token.clone());
    manager.live.write().await.insert("worker".into(), live);
    let task_path = manager
        .cfg_path()
        .parent()
        .unwrap()
        .join("data/tasks")
        .join(format!("{}.toml", task.id));
    let fault = crate::paths::fail_writes(&task_path);
    // A successful listing confirms the pane disappeared while its reader was active.
    manager.reader_ended("worker".into(), token.clone()).await;
    assert!(!manager.live.read().await.contains_key("worker"));
    assert!(!private.exists());
    let pending = manager
        .task_store()
        .task_for_async("host", &task.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pending.status, crate::tasks::Status::Queued);
    drop(fault);
    // Repeated reader completion cannot replace retained detailed exit evidence.
    manager.reader_ended("worker".into(), token).await;
    // Advance only this owner's retry deadline; runtime retick supplies the actual retry.
    manager.make_worker_failures_due();
    manager.retick().await;
    let saved = manager
        .task_store()
        .task_for_async("host", &task.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved.status, crate::tasks::Status::Failed);
    assert_eq!(
        saved.note.as_deref(),
        Some("worker session worker: pane disappeared; exit status unknown")
    );
    assert!(manager.worker_failure_delay().is_none());
}

#[tokio::test]
async fn a_saved_shell_closed_by_the_user_is_forgotten_and_a_signalled_one_kept() {
    let Some(_root) = crate::test_support::isolated() else {
        return;
    };
    assert!(crate::tmux::Tmux::exited_by_itself(
        "exit status 0, signal "
    ));
    assert!(!crate::tmux::Tmux::exited_by_itself(
        "exit status , signal 1"
    ));
    assert!(!crate::tmux::Tmux::exited_by_itself(
        "pane disappeared; exit status unknown"
    ));
    assert!(crate::tmux::Tmux::exited_cleanly("exit status 0, signal "));
    assert!(!crate::tmux::Tmux::exited_cleanly("exit status 1, signal "));
    assert!(!crate::tmux::Tmux::exited_cleanly("exit status , signal 2"));
    let socket = crate::test_support::TmuxSocket::new();
    let manager = crate::session::test_manager_with_socket(Config::default(), socket.path.clone());
    manager
        .tmux
        .spawn(
            "keeper",
            "/tmp",
            80,
            24,
            &["sleep".into(), "2147483647".into()],
            false,
        )
        .await
        .unwrap();
    for (name, script, kept) in [
        ("closed", "exit 0", false),
        ("hungup", "kill -HUP $$", true),
    ] {
        manager
            .host_records
            .remember(&manager, name, "", "/tmp")
            .await
            .unwrap();
        manager
            .tmux
            .spawn(
                name,
                "/tmp",
                80,
                24,
                &["sleep".into(), "2147483647".into()],
                false,
            )
            .await
            .unwrap();
        manager.tmux.retain_exit(name).await.unwrap();
        let token = Arc::new(());
        let mut live = Live::new(SessionCfg {
            name: name.into(),
            ..Default::default()
        });
        live.role = SessionRole::HostShell;
        live.process_running = true;
        live.set_state(State::Working);
        live.capture.reader_token = Some(token.clone());
        manager.live.write().await.insert(name.into(), live);
        manager
            .tmux
            .start_command(name, "/tmp", &["sh".into(), "-c".into(), script.into()])
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while manager.tmux.pane_exit(name).await.unwrap().is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        manager.reader_ended(name.into(), token).await;
        let saved = manager
            .config()
            .await
            .host_terminals
            .iter()
            .any(|tab| tab.name == name);
        assert_eq!(saved, kept, "{name} record");
        assert_eq!(
            manager.live.read().await.contains_key(name),
            kept,
            "{name} row"
        );
    }
}

#[tokio::test]
async fn reattaching_a_live_pane_shares_the_session_boundary() {
    let socket = crate::test_support::TmuxSocket::new();
    let manager = crate::session::test_manager_with_socket(Config::default(), socket.path.clone());
    manager
        .tmux
        .spawn(
            "target",
            "/tmp",
            80,
            24,
            &["sleep".into(), "60".into()],
            true,
        )
        .await
        .unwrap();
    let token = Arc::new(());
    let mut row = Live::new(SessionCfg {
        name: "target".into(),
        ..Default::default()
    });
    row.role = SessionRole::HostShell;
    row.process_running = true;
    row.set_state(State::Working);
    row.capture.reader_token = Some(token.clone());
    row.capture.emu = Some(Arc::new(Mutex::new(SessionEmu::new(80, 24))));
    manager.live.write().await.insert("target".into(), row);

    let started = manager.tmux.stall_next_attach_for_test();
    let ended = {
        let manager = manager.clone();
        tokio::spawn(async move { manager.reader_ended("target".into(), token).await })
    };
    tokio::time::timeout(Duration::from_secs(5), started)
        .await
        .expect("reattachment never started")
        .unwrap();
    // Another request's shared admission is not held behind the stalled attach.
    tokio::time::timeout(
        Duration::from_secs(1),
        manager.session_read_operation(async {}),
    )
    .await
    .expect("reattachment held the session boundary exclusively");
    assert!(!ended.is_finished());

    tokio::time::timeout(Duration::from_secs(15), ended)
        .await
        .expect("stalled reattachment did not time out")
        .unwrap();
    let live = manager.live.read().await;
    assert_ne!(live["target"].state, State::Down);
}
