use super::*;
use crate::application::workers::Workers;
use crate::application::workers::tests::{allocation_fixture, template};
use crate::application::workers::{
    WorkerCheckout, WorkerRequest, WorkerSpawn, worker_session_from_template,
};
use crate::application::worktrees::WorktreeRequest;
use crate::application::worktrees::Worktrees;
use crate::config::{AgentPermissions, Config, Daemon, Limits, ProjectCfg, SessionCfg};
use std::path::PathBuf;

#[tokio::test]
async fn an_agent_that_may_spawn_uses_any_template() {
    let agent = |name: &str, spawn| {
        let mut agent = SessionCfg::named(name).in_project("repo");
        agent.permissions.spawn = spawn;
        agent
    };
    let manager = crate::session::test_manager(Config {
        projects: vec![ProjectCfg::at("repo", "/tmp")],
        sessions: vec![
            agent("caller", crate::config::ProjectScope::Project),
            agent("denied", crate::config::ProjectScope::Deny),
        ],
        ..Default::default()
    });
    manager
        .application
        .templates
        .store_for_test()
        .write()
        .await
        .templates = vec![template("review"), template("team-review")];
    for caller in [crate::tasks::HOST, "caller"] {
        for requested in ["review", "team-review"] {
            let found = manager.spawnable_worker_template(caller, requested).await;
            assert_eq!(found.unwrap().name, requested);
        }
        let error = manager
            .spawnable_worker_template(caller, "deleted")
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("no such agent template"), "{error}");
    }
    let error = manager
        .spawnable_worker_template("denied", "review")
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("cannot spawn workers"), "{error}");
}

#[tokio::test]
async fn scoped_worker_callers_cannot_cross_project_contexts() {
    let manager = crate::session::test_manager(Config {
        projects: vec![
            ProjectCfg::at("repo", "/tmp"),
            ProjectCfg::at("other", "/tmp"),
        ],
        sessions: vec![SessionCfg::named("caller").in_project("repo")],
        ..Default::default()
    });
    assert_eq!(
        Workers::new(&crate::application::Application::from_runtime(&manager))
            .worker_project("caller", "")
            .await
            .unwrap(),
        "repo"
    );
    let error = Workers::new(&crate::application::Application::from_runtime(&manager))
        .worker_project("caller", "other")
        .await
        .unwrap_err();
    let error = error.to_string();
    assert!(error.contains("only in project repo"), "{error}");
}

#[tokio::test]
async fn worker_names_are_explicitly_coined_without_name_inference() {
    let manager = crate::session::test_manager(Config {
        settings: crate::config::Settings {
            daemon: Daemon::default(),
            ..Default::default()
        },
        projects: vec![ProjectCfg::at("repo", "/tmp")],
        sessions: vec![SessionCfg::named("caller").in_project("repo")],
        ..Default::default()
    });
    let fresh = |caller: &'static str| {
        let manager = manager.clone();
        async move {
            manager
                .session_operation(async {
                    let name = manager.reserve_worker_name("repo", caller, "").await;
                    let mut session = SessionCfg::default();
                    manager
                        .claim_worker_identity(&mut session, &name.unwrap())
                        .await
                        .unwrap();
                    session.name
                })
                .await
        }
    };
    assert_eq!(fresh("caller").await, "caller-worker");
    manager
        .live
        .write()
        .await
        .insert("caller-worker".into(), Live::new(SessionCfg::default()));
    assert_eq!(fresh("caller").await, "caller-worker-2");

    // An agent's workers are named after it, never after the selected template.
    assert_eq!(fresh("other").await, "other-worker");
}

#[tokio::test]
async fn invalid_worker_template_is_rejected_before_task_creation() {
    let manager = crate::session::test_manager(Config {
        projects: vec![ProjectCfg::at("repo", "/tmp")],
        ..Default::default()
    });

    let error = Workers::new(&crate::application::Application::from_runtime(&manager))
        .spawn_worker(
            crate::tasks::HOST.into(),
            "repo".into(),
            "missing".into(),
            "inspect the build".into(),
            false,
        )
        .await
        .unwrap_err()
        .to_string();

    assert!(error.contains("no such agent template: missing"), "{error}");
    assert!(
        manager
            .task_store()
            .all_tasks_async()
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn durable_worker_parent_survives_a_daemon_restart() {
    let dir = std::env::temp_dir().join(format!(
        "slopd-worker-restart-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let project_dir = dir.join("repo");
    std::fs::create_dir_all(&project_dir).unwrap();

    let mut config = Config {
        projects: vec![ProjectCfg::at(
            "repo",
            project_dir.to_string_lossy().into_owned(),
        )],
        sessions: vec![
            SessionCfg::named("caller")
                .in_project("repo")
                .with_state_id("1111111111111111"),
            SessionCfg {
                name: "caller-worker".into(),
                project: "repo".into(),
                worker: true,
                parent: "caller".into(),
                parent_id: "1111111111111111".into(),
                task_id: "task-7".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let config_path = dir.join("config.toml");
    config.daemon.token = "test-root-token".into();
    crate::config::fixtures::save(&config, &config_path)
        .await
        .unwrap();

    // A new daemon reads the durable config before it repopulates its live session table.
    let reloaded = Config::load(&config_path).await.unwrap();
    let manager = crate::session::test_manager(reloaded);
    manager.sync_from_config().await;
    let child = manager
        .views()
        .await
        .into_iter()
        .find(|session| session.name == "caller-worker")
        .expect("worker restored after restart");

    assert!(child.worker.enabled);
    assert!(child.worker.durable);
    assert_eq!(child.worker.parent, "caller");
    assert_eq!(child.worker.task_id, "task-7");
    drop(std::fs::remove_dir_all(dir));
}

#[tokio::test]
async fn invalid_worker_callers_and_projects_leave_no_tasks_or_sessions() {
    let manager = crate::session::test_manager(Config {
        projects: vec![ProjectCfg::at("repo", "/tmp")],
        sessions: vec![SessionCfg::named("orphan")],
        ..Default::default()
    });
    for (caller, project, message) in [
        (" ", "repo", "caller identity"),
        ("missing", "repo", "no such caller session"),
        (crate::tasks::HOST, "", "project context"),
        (crate::tasks::HOST, "missing", "no such project"),
        ("orphan", "repo", "no project context"),
    ] {
        let error = Workers::new(&crate::application::Application::from_runtime(&manager))
            .spawn_worker(
                caller.into(),
                project.into(),
                "review".into(),
                "work".into(),
                false,
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains(message), "{error:#}");
        assert!(
            manager
                .task_store()
                .all_tasks_async()
                .await
                .unwrap()
                .is_empty()
        );
        assert!(manager.live.read().await.is_empty());
        assert_eq!(manager.config().await.sessions.len(), 1);
    }
}

#[tokio::test]
async fn worker_name_allocation_skips_saved_agents_and_host_tabs() {
    let manager = crate::session::test_manager(Config {
        sessions: vec![SessionCfg::named("caller-worker")],
        host_terminals: vec![crate::config::HostTerminalCfg {
            name: "caller-worker-2".into(),
            ..Default::default()
        }],
        ..Default::default()
    });
    manager
        .session_operation(async {
            let name = manager
                .reserve_worker_name("repo", "caller", "")
                .await
                .unwrap();
            let mut session = SessionCfg::default();
            manager
                .claim_worker_identity(&mut session, &name)
                .await
                .unwrap();
            assert_eq!(session.name, "caller-worker-3");
        })
        .await;
}

#[tokio::test]
async fn one_shot_registration_is_live_only_and_keeps_worker_identity() {
    let manager = crate::session::test_manager(Config::default());
    let mut worker =
        worker_session_from_template(&template("review"), "child".into(), "repo", "parent");
    worker.task_id = "task-1".into();
    manager.register_temporary_worker(&worker).await;
    assert!(manager.config().await.sessions.is_empty());
    let rows = manager.live.read().await;
    let row = &rows["child"];
    assert!(!row.role.is_durable_agent());
    assert_eq!(row.state, State::Down);
    assert_eq!(row.cfg.state_id, worker.state_id);
    assert_eq!(row.cfg.task_id, "task-1");
    assert_eq!(row.cfg.parent, "parent");
}

#[tokio::test]
async fn unusable_worker_templates_fail_before_creating_mailbox_records() {
    for (network, command, message) in [
        (NetworkMode::None, "echo ready", "disables networking"),
        (NetworkMode::Private, " ", "executable command"),
    ] {
        let manager = crate::session::test_manager(Config {
            projects: vec![ProjectCfg::at("repo", "/tmp")],
            ..Default::default()
        });
        let mut selected = template("review");
        selected.defaults.network = Some(network);
        selected.defaults.cmd = Some(command.into());
        // Blank overrides select the default preset. A missing command preset
        // exercises the unresolved-command rejection without launching a process.
        if command.trim().is_empty() {
            selected.defaults.command = Some("missing-command-preset".into());
        }
        manager
            .application
            .templates
            .store_for_test()
            .write()
            .await
            .templates = vec![selected];
        let error = Workers::new(&crate::application::Application::from_runtime(&manager))
            .spawn_worker(
                crate::tasks::HOST.into(),
                "repo".into(),
                "review".into(),
                "work".into(),
                false,
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains(message), "{error:#}");
        assert!(
            manager
                .task_store()
                .all_tasks_async()
                .await
                .unwrap()
                .is_empty()
        );
        assert!(manager.config().await.sessions.is_empty());
        assert!(manager.live.read().await.is_empty());
    }
}

#[tokio::test]
async fn new_checkout_preflight_rejects_invalid_workers_without_allocating() {
    let (manager, root, main) = allocation_fixture();
    let mut selected = template("review");
    selected.defaults.network = Some(NetworkMode::None);
    manager
        .application
        .templates
        .store_for_test()
        .write()
        .await
        .templates = vec![selected];
    for (body, selected, expected) in [
        (" ", "review", "task text cannot be empty"),
        ("work", "missing", "no such agent template"),
        ("work", "review", "disables networking"),
    ] {
        let error = Workers::new(&crate::application::Application::from_runtime(&manager))
            .create_worker(WorkerRequest {
                name: String::new(),
                caller: crate::tasks::HOST.into(),
                project: "repo".into(),
                template: selected.into(),
                body: body.into(),
                durable: false,
                checkout: WorkerCheckout::New {
                    base: String::new(),
                    name: "unallocated".into(),
                },
                options: Default::default(),
                run: None,
            })
            .await
            .unwrap_err();
        assert!(error.to_string().contains(expected), "{error:#}");
        assert!(manager.worktree_records().worktrees.is_empty());
        assert!(
            manager
                .task_store()
                .all_tasks_async()
                .await
                .unwrap()
                .is_empty()
        );
        assert!(manager.config().await.sessions.is_empty());
        assert!(manager.live.read().await.is_empty());
    }
    let listed = crate::worktrees::git(&main, &["worktree", "list", "--porcelain"])
        .await
        .unwrap();
    assert!(!listed.contains("unallocated"));
    std::fs::remove_dir_all(root).unwrap();
}

use crate::test_support::isolated_worker_runtime;

async fn worker_runtime_fixture() -> (Arc<SessionRuntime>, PathBuf) {
    let (manager, root, _) = allocation_fixture();
    let mut selected = template("review");
    selected.defaults.network = Some(NetworkMode::Host);
    selected.defaults.limits = Limits::default();
    selected.defaults.cmd = Some("/bin/sleep 60".into());
    selected.defaults.persistent_tmp = Some(false);
    manager
        .application
        .templates
        .store_for_test()
        .write()
        .await
        .templates = vec![selected];
    (manager, root)
}

fn worker_request(durable: bool, checkout: WorkerCheckout) -> WorkerRequest {
    WorkerRequest {
        name: String::new(),
        caller: crate::tasks::HOST.into(),
        project: "repo".into(),
        template: "review".into(),
        body: "inspect the build".into(),
        durable,
        checkout,
        options: Default::default(),
        run: None,
    }
}

fn new_worker_checkout() -> WorkerCheckout {
    WorkerCheckout::New {
        base: String::new(),
        name: "worker-checkout".into(),
    }
}

#[tokio::test]
async fn worker_creation_commits_task_session_and_checkout_before_returning() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    for durable in [false, true] {
        let (manager, root) = worker_runtime_fixture().await;
        let existing = Worktrees::new(&crate::application::Application::from_runtime(&manager))
            .create_worktree(WorktreeRequest {
                project: "repo".into(),
                name: "existing".into(),
                ..Default::default()
            })
            .await
            .unwrap();
        for checkout in [
            WorkerCheckout::Existing(existing.id.clone()),
            WorkerCheckout::Existing(existing.name.clone()),
            new_worker_checkout(),
        ] {
            let spawned = Workers::new(&crate::application::Application::from_runtime(&manager))
                .create_worker(worker_request(durable, checkout))
                .await
                .unwrap();
            let tasks = manager.task_store().all_tasks_async().await.unwrap();
            let task = tasks
                .iter()
                .find(|task| task.id == spawned.task.id)
                .unwrap();
            assert_eq!(task.status, crate::tasks::Status::Queued);
            assert_eq!(task.body, "inspect the build");
            assert_eq!(task.worker.as_ref().unwrap().durable, durable);
            assert_eq!(task.worker.as_ref().unwrap().parent, crate::tasks::HOST);
            let session = manager.session_cfg(&spawned.session).await.unwrap();
            assert_eq!(session.task_id, task.id);
            assert!(session.worker);
            assert!(!session.autostart && !session.auto_resume);
            assert!(!session.state_id.is_empty());
            assert!(manager.tmux.exists(&spawned.session).await);
            assert!(
                manager.live.read().await[&spawned.session]
                    .capture
                    .reader
                    .is_some()
            );
            let persisted = Config::load(manager.cfg_path()).await.unwrap();
            assert_eq!(persisted.session(&spawned.session).is_some(), durable);
            if durable {
                assert_eq!(
                    persisted.session(&spawned.session).unwrap().state_id,
                    session.state_id
                );
            }
            let records = manager.worktree_records();
            let selected = records
                .worktrees
                .iter()
                .find(|tree| tree.id == session.worktree)
                .unwrap();
            assert!(Path::new(&selected.path).is_dir());
            manager.stop(&spawned.session).await.unwrap();
            assert!(
                manager
                    .worktree_records()
                    .worktrees
                    .iter()
                    .any(|tree| tree.id == selected.id)
            );
            assert!(
                Path::new(&selected.path).is_dir(),
                "worker cleanup must preserve checkout"
            );
        }
        assert_eq!(manager.worktree_records().worktrees.len(), 2);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[tokio::test]
async fn worker_start_failure_retains_only_durable_session_and_its_new_checkout() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    for durable in [false, true] {
        let (manager, root) = worker_runtime_fixture().await;
        let (reached, release) = crate::test_support::pause(&manager.reader_attach_pause);
        let owner = manager.clone();
        let operation = tokio::spawn(async move {
            Workers::new(&crate::application::Application::from_runtime(&owner))
                .create_worker(worker_request(durable, new_worker_checkout()))
                .await
        });
        tokio::time::timeout(Duration::from_secs(20), reached.notified())
            .await
            .unwrap();
        let task = manager
            .task_store()
            .all_tasks_async()
            .await
            .unwrap()
            .pop()
            .unwrap();
        assert_eq!(task.status, crate::tasks::Status::Queued);
        let checkout = manager.worktree_records().worktrees[0].clone();
        manager.tmux.kill(&task.to).await.unwrap();
        release.notify_one();
        let error = tokio::time::timeout(Duration::from_secs(20), operation)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        assert!(format!("{error:#}").contains("reader"), "{error:#}");
        let task = manager
            .task_store()
            .all_tasks_async()
            .await
            .unwrap()
            .pop()
            .unwrap();
        assert_eq!(task.status, crate::tasks::Status::Failed);
        assert_eq!(manager.config().await.session(&task.to).is_some(), durable);
        assert_eq!(manager.live.read().await.contains_key(&task.to), durable);
        assert_eq!(
            manager.worktree_records().worktrees.len(),
            usize::from(durable)
        );
        assert_eq!(Path::new(&checkout.path).exists(), durable);
        assert!(!manager.tmux.exists(&task.to).await);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[tokio::test]
async fn cancelled_worker_start_finishes_commit_and_preserves_attached_checkout() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root) = worker_runtime_fixture().await;
    let (reached, release) = crate::test_support::pause(&manager.reader_attach_pause);
    let owner = manager.clone();
    let operation = tokio::spawn(async move {
        Workers::new(&crate::application::Application::from_runtime(&owner))
            .create_worker(worker_request(true, new_worker_checkout()))
            .await
    });
    tokio::time::timeout(Duration::from_secs(20), reached.notified())
        .await
        .unwrap();
    operation.abort();
    assert!(operation.await.unwrap_err().is_cancelled());
    manager.session_boundary.try_write().unwrap_err();
    release.notify_one();
    tokio::time::timeout(Duration::from_secs(20), manager.session_operation(async {}))
        .await
        .unwrap();
    let task = manager
        .task_store()
        .all_tasks_async()
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(task.status, crate::tasks::Status::Queued);
    assert!(manager.tmux.exists(&task.to).await);
    let checkout = manager.worktree_records().worktrees[0].clone();
    assert!(Path::new(&checkout.path).is_dir());
    assert_eq!(
        manager.config().await.session(&task.to).unwrap().worktree,
        checkout.id
    );
    manager.stop(&task.to).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn worker_registration_failure_fails_task_and_rolls_back_new_checkout() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root) = worker_runtime_fixture().await;
    // Pause after allocation but before task/agent publication, while preserving
    // the coordinator's accepted configuration and request context.
    let spawn_guard = manager.worker_spawn.lock().await;
    let mut events = manager.application.subscribe();
    let owner = manager.clone();
    let operation = tokio::spawn(async move {
        Workers::new(&crate::application::Application::from_runtime(&owner))
            .create_worker(worker_request(true, new_worker_checkout()))
            .await
    });
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if matches!(events.recv().await.unwrap().event(), Event::Projects { .. }) {
                break;
            }
        }
    })
    .await
    .unwrap();
    // Fail publication even as root, while still permitting identity inventory.
    let agents = manager
        .workspace
        .configuration
        .records
        .binding
        .data
        .join("agents");
    let fault = crate::paths::fail_writes(&agents);
    drop(spawn_guard);
    let error = tokio::time::timeout(Duration::from_secs(20), operation)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert!(format!("{error:#}").contains("injected persistence failure"));
    let task = manager
        .task_store()
        .all_tasks_async()
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(task.status, crate::tasks::Status::Failed);
    assert!(
        task.note
            .as_deref()
            .unwrap()
            .contains("could not persist worker session")
    );
    assert!(manager.config().await.sessions.is_empty());
    assert!(manager.live.read().await.is_empty());
    assert!(manager.worktree_records().worktrees.is_empty());
    let checkout =
        crate::worktrees::project_root(&manager.config().await.projects[0]).join("worker-checkout");
    assert!(!checkout.exists());
    drop(fault);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn automatic_worker_names_use_project_for_host_and_caller_for_agents() {
    let socket = crate::test_support::TmuxSocket::new();
    let manager = crate::session::test_manager_with_socket(Config::default(), socket.path.clone());
    manager
        .tmux
        .spawn("reviewer-worker", "/tmp", 80, 24, &["cat".into()], false)
        .await
        .unwrap();
    manager
        .session_operation(async {
            let project = "slopworld.dev tools";
            let mut session = SessionCfg::default();
            let first = manager
                .reserve_worker_name(project, crate::tasks::HOST, "")
                .await
                .unwrap();
            manager
                .claim_worker_identity(&mut session, &first)
                .await
                .unwrap();
            assert_eq!(session.name, "slopworld-dev-tools-worker");
            assert!(!session.state_id.is_empty());
            let held = manager
                .reserve_worker_name(project, crate::tasks::HOST, "")
                .await
                .unwrap();
            manager
                .claim_worker_identity(&mut session, &held)
                .await
                .unwrap();
            assert_eq!(session.name, "slopworld-dev-tools-worker-2");
            manager.live.write().await.insert(
                "slopworld-dev-tools-worker".into(),
                Live::new(SessionCfg::default()),
            );
            drop(first);
            let third = manager
                .reserve_worker_name(project, crate::tasks::HOST, "")
                .await
                .unwrap();
            manager
                .claim_worker_identity(&mut session, &third)
                .await
                .unwrap();
            assert_eq!(session.name, "slopworld-dev-tools-worker-3");
            let agent = manager
                .reserve_worker_name(project, "reviewer", "")
                .await
                .unwrap();
            manager
                .claim_worker_identity(&mut session, &agent)
                .await
                .unwrap();
            assert_eq!(session.name, "reviewer-worker-2");
        })
        .await;
}

#[tokio::test]
async fn numbered_worker_names_skip_every_taken_name() {
    let socket = crate::test_support::TmuxSocket::new();
    let manager = crate::session::test_manager_with_socket(
        Config {
            sessions: vec![SessionCfg::named("hunt-fixer")],
            ..Default::default()
        },
        socket.path.clone(),
    );
    manager
        .session_operation(async {
            let second = manager.reserve_numbered_worker_name("hunt-fixer").await;
            let second = second.unwrap();
            assert_eq!(second.name, "hunt-fixer-2");
            let third = manager.reserve_numbered_worker_name("hunt-fixer").await;
            assert_eq!(third.unwrap().name, "hunt-fixer-3");
            drop(second);
            let again = manager.reserve_numbered_worker_name("hunt-fixer").await;
            assert_eq!(again.unwrap().name, "hunt-fixer-2");
            // The host's own name is no worker's.
            let host = manager
                .reserve_numbered_worker_name(crate::tasks::HOST)
                .await;
            assert_eq!(host.unwrap().name, format!("{}-2", crate::tasks::HOST));
            assert!(manager.reserve_numbered_worker_name("a:b").await.is_err());
        })
        .await;
}

#[tokio::test]
async fn custom_worker_names_are_exact_and_reject_every_occupied_namespace() {
    let socket = crate::test_support::TmuxSocket::new();
    let manager = crate::session::test_manager_with_socket(
        Config {
            sessions: vec![SessionCfg::named("saved")],
            host_terminals: vec![crate::config::HostTerminalCfg {
                name: "shell".into(),
                ..Default::default()
            }],
            ..Default::default()
        },
        socket.path.clone(),
    );
    manager
        .tmux
        .spawn("orphan", "/tmp", 80, 24, &["cat".into()], false)
        .await
        .unwrap();
    manager
        .live
        .write()
        .await
        .insert("running".into(), Live::new(SessionCfg::default()));
    manager
        .session_operation(async {
            let mut session = SessionCfg {
                project: "repo".into(),
                ..Default::default()
            };
            let held = manager
                .reserve_worker_name("repo", crate::tasks::HOST, "pending")
                .await
                .unwrap();
            for name in [
                "saved",
                "shell",
                "running",
                "orphan",
                "pending",
                crate::tasks::HOST,
            ] {
                let error = manager
                    .reserve_worker_name("repo", crate::tasks::HOST, name)
                    .await
                    .err()
                    .unwrap();
                assert!(error.to_string().contains("already in use"), "{error}");
            }
            drop(held);
            drop(
                manager
                    .reserve_worker_name("repo", crate::tasks::HOST, "pending")
                    .await
                    .unwrap(),
            );
            for name in [
                "two words",
                "with:colon",
                "with.period",
                "$0",
                "=shell",
                "%1",
                "o*",
            ] {
                assert!(
                    manager
                        .reserve_worker_name("repo", crate::tasks::HOST, name)
                        .await
                        .is_err()
                );
            }
            let name = manager
                .reserve_worker_name("repo", crate::tasks::HOST, "build-review")
                .await
                .unwrap();
            manager
                .claim_worker_identity(&mut session, &name)
                .await
                .unwrap();
            assert_eq!(session.name, "build-review");
            assert_eq!(session.project, "repo");
            assert!(
                manager
                    .task_store()
                    .all_tasks_async()
                    .await
                    .unwrap()
                    .is_empty()
            );
        })
        .await;
}

/// Hold the next worktree creation at `slot` and return its release.
async fn paused_at(
    slot: &crate::test_support::Pause,
    start: impl std::future::Future<Output = ()>,
) -> Arc<tokio::sync::Notify> {
    let (reached, release) = crate::test_support::pause(slot);
    start.await;
    tokio::time::timeout(Duration::from_secs(20), reached.notified())
        .await
        .unwrap();
    release
}

type Spawn = tokio::task::JoinHandle<anyhow::Result<crate::application::workers::WorkerSpawn>>;

fn spawn_named(manager: &Arc<SessionRuntime>, name: &str, checkout: WorkerCheckout) -> Spawn {
    let owner = manager.clone();
    let request = WorkerRequest {
        name: name.into(),
        ..worker_request(true, checkout)
    };
    tokio::spawn(async move {
        Workers::new(&crate::application::Application::from_runtime(&owner))
            .create_worker(request)
            .await
    })
}

/// Start a spawn of `name` into a new checkout, held after its record and before `git worktree add`.
async fn spawn_paused_in_git(
    manager: &Arc<SessionRuntime>,
    name: &str,
) -> (Spawn, Arc<tokio::sync::Notify>) {
    let mut operation = None;
    let release = paused_at(&manager.worktree_allocation_pause, async {
        operation = Some(spawn_named(manager, name, new_worker_checkout()));
    })
    .await;
    (operation.unwrap(), release)
}

async fn joined<T>(handle: tokio::task::JoinHandle<T>) -> T {
    tokio::time::timeout(Duration::from_secs(20), handle)
        .await
        .unwrap()
        .unwrap()
}

fn new_checkout_path(cfg: &Config) -> PathBuf {
    crate::worktrees::project_root(&cfg.projects[0]).join("worker-checkout")
}

#[tokio::test]
async fn spawn_holds_no_session_boundary_while_git_allocates() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root) = worker_runtime_fixture().await;
    let (operation, release) = spawn_paused_in_git(&manager, "slow").await;
    drop(manager.session_boundary.try_write().unwrap());
    tokio::time::timeout(Duration::from_secs(20), manager.session_operation(async {}))
        .await
        .expect("an exclusive session operation must not wait for worker Git allocation");
    assert_eq!(manager.reserved_worker_names(), ["slow"]);
    assert!(
        manager
            .task_store()
            .all_tasks_async()
            .await
            .unwrap()
            .is_empty()
    );
    release.notify_one();
    let spawned = joined(operation).await.unwrap();
    assert_eq!(spawned.session, "slow");
    assert!(manager.reserved_worker_names().is_empty());
    manager.stop(&spawned.session).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn concurrent_spawns_of_one_name_admit_only_the_first() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root) = worker_runtime_fixture().await;
    let (first, release) = spawn_paused_in_git(&manager, "twin").await;
    let error = joined(spawn_named(
        &manager,
        "twin",
        WorkerCheckout::Existing(String::new()),
    ))
    .await
    .err()
    .unwrap();
    assert!(format!("{error:#}").contains("already in use"), "{error:#}");
    release.notify_one();
    assert_eq!(joined(first).await.unwrap().session, "twin");
    assert_eq!(
        manager.task_store().all_tasks_async().await.unwrap().len(),
        1
    );
    manager.stop("twin").await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn failed_git_inspection_releases_the_name_and_leaves_no_worktree() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root) = worker_runtime_fixture().await;
    let mut operation = None;
    let release = paused_at(&manager.worktree_inspection_pause, async {
        operation = Some(spawn_named(&manager, "doomed", new_worker_checkout()));
    })
    .await;
    // The requested branch appears while the spawn waits, so worktree creation refuses it.
    crate::test_support::run_git(&root.join("repo"), &["branch", "worker-checkout"]);
    release.notify_one();
    let error = joined(operation.unwrap()).await.err().unwrap();
    assert!(format!("{error:#}").contains("already exists"), "{error:#}");
    assert!(manager.reserved_worker_names().is_empty());
    assert!(manager.worktree_records().worktrees.is_empty());
    assert!(!new_checkout_path(&*manager.config().await).exists());
    assert!(
        manager
            .task_store()
            .all_tasks_async()
            .await
            .unwrap()
            .is_empty()
    );
    assert!(manager.config().await.session("doomed").is_none());
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn cancelled_spawn_during_git_releases_the_name_and_removes_its_worktree() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root) = worker_runtime_fixture().await;
    let (operation, release) = spawn_paused_in_git(&manager, "abandoned").await;
    operation.abort();
    assert!(operation.await.unwrap_err().is_cancelled());
    assert!(manager.reserved_worker_names().is_empty());
    // Allocation is owned and finishes; its unclaimed checkout is then removed.
    release.notify_one();
    let checkout = new_checkout_path(&*manager.config().await);
    tokio::time::timeout(Duration::from_secs(20), async {
        while !manager.worktree_records().worktrees.is_empty() || checkout.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("abandoned spawn must remove its new worktree");
    assert!(
        manager
            .task_store()
            .all_tasks_async()
            .await
            .unwrap()
            .is_empty()
    );
    assert!(manager.live.read().await.is_empty());
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn second_creation_of_an_allocating_checkout_path_is_refused() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root) = worker_runtime_fixture().await;
    let worktrees = Worktrees::new(&crate::application::Application::from_runtime(&manager));
    let request = || WorktreeRequest {
        project: "repo".into(),
        name: "shared".into(),
        ..Default::default()
    };
    let mut first = None;
    let release = paused_at(&manager.worktree_allocation_pause, async {
        let (worktrees, request) = (worktrees.clone(), request());
        first = Some(tokio::spawn(async move {
            worktrees.create_worktree(request).await
        }));
    })
    .await;
    let error = worktrees.create_worktree(request()).await.unwrap_err();
    assert!(format!("{error:#}").contains("already"), "{error:#}");
    release.notify_one();
    let created = joined(first.unwrap()).await.unwrap();
    let records = manager.worktree_records().worktrees;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].id, created.id);
    assert!(Path::new(&created.path).is_dir());
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn remove_and_rename_refuse_a_checkout_that_a_spawn_is_allocating() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root) = worker_runtime_fixture().await;
    let (operation, release) = spawn_paused_in_git(&manager, "builder").await;
    let id = manager.worktree_records().worktrees[0].id.clone();
    let worktrees = Worktrees::new(&crate::application::Application::from_runtime(&manager));
    let removal = worktrees
        .remove_worktree("repo".into(), id.clone(), crate::flows::events::Actor::Host)
        .await
        .unwrap_err();
    assert!(
        format!("{removal:#}").contains("still being created"),
        "{removal:#}"
    );
    let rename = worktrees
        .rename_worktree("repo".into(), id.clone(), "renamed".into())
        .await
        .unwrap_err();
    assert!(format!("{rename:#}").contains("only ready"), "{rename:#}");
    release.notify_one();
    let spawned = joined(operation).await.unwrap();
    let session = manager.session_cfg(&spawned.session).await.unwrap();
    assert_eq!(session.worktree, id);
    assert!(new_checkout_path(&*manager.config().await).is_dir());
    manager.stop(&spawned.session).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

async fn capped_worker_fixture(max_running: u32) -> (Arc<SessionRuntime>, PathBuf, Workers) {
    let (manager, root) = worker_runtime_fixture().await;
    manager
        .config_authority
        .write()
        .await
        .daemon
        .workers
        .max_running = max_running;
    let workers = Workers::new(&crate::application::Application::from_runtime(&manager));
    (manager, root, workers)
}

async fn task_status(manager: &Arc<SessionRuntime>, id: &str) -> crate::tasks::Status {
    manager
        .task_store()
        .task_any_async(id)
        .await
        .unwrap()
        .unwrap()
        .status
}

#[tokio::test]
async fn spawns_over_the_cap_wait_and_start_oldest_first_when_a_slot_frees() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    let queue = manager.application.worker_queue.clone();
    let request = || worker_request(false, WorkerCheckout::Existing(String::new()));

    let first = workers.create_worker(request()).await.unwrap();
    assert_eq!(first.queued_ahead, None);
    assert!(manager.tmux.exists(&first.session).await);

    let second = workers.create_worker(request()).await.unwrap();
    let third = workers.create_worker(request()).await.unwrap();
    assert_eq!(second.queued_ahead, Some(0));
    assert_eq!(third.queued_ahead, Some(1));
    for queued in [&second, &third] {
        // Session and task exist; only the process waits.
        assert!(!manager.tmux.exists(&queued.session).await);
        assert_eq!(
            manager.session_cfg(&queued.session).await.unwrap().task_id,
            queued.task.id
        );
        assert_eq!(
            task_status(&manager, &queued.task.id).await,
            crate::tasks::Status::Queued
        );
    }
    assert_eq!(queue.ahead(&third.task.id), Some(1));

    // A full slot leaves the queue alone.
    workers.dispatch_queued().await;
    assert!(!manager.tmux.exists(&second.session).await);
    assert_eq!(queue.len(), 2);

    manager.stop(&first.session).await.unwrap();
    workers.dispatch_queued().await;
    assert!(manager.tmux.exists(&second.session).await);
    assert!(!manager.tmux.exists(&third.session).await);
    assert_eq!(queue.ahead(&second.task.id), None);
    assert_eq!(queue.ahead(&third.task.id), Some(0));
    assert_eq!(workers.occupied_slots().await, 1);

    manager.stop(&second.session).await.unwrap();
    workers.dispatch_queued().await;
    assert!(manager.tmux.exists(&third.session).await);
    assert!(queue.is_empty());
    manager.stop(&third.session).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

/// Waits until the pane shows the delivered text; the terminal wraps it anywhere.
async fn pane_shows(manager: &Arc<SessionRuntime>, name: &str, text: &str) {
    let squeezed = |text: &str| text.split_whitespace().collect::<String>();
    let mut shown = String::new();
    for _ in 0..3_000 {
        shown = squeezed(&manager.tmux.capture(name, 0).await.unwrap().lines.concat());
        if shown.contains(&squeezed(text)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("{name} never showed {text:?}: {shown}");
}

#[tokio::test]
async fn spawned_and_directly_started_workers_get_the_same_fixed_first_message() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let message =
        "You are a SlopWorld worker. Run `slopctl task accept` and follow what it prints.";
    let (manager, root, workers) = capped_worker_fixture(1).await;
    let request = || worker_request(false, WorkerCheckout::Existing(String::new()));
    let launched = workers.create_worker(request()).await.unwrap();
    pane_shows(&manager, &launched.session, message).await;

    // A direct start bypasses the cap; the next dispatch delivers the message.
    let queued = workers.create_worker(request()).await.unwrap();
    assert!(queued.queued_ahead.is_some());
    manager.start(&queued.session).await.unwrap();
    workers.dispatch_queued().await;
    pane_shows(&manager, &queued.session, message).await;

    manager.stop(&launched.session).await.unwrap();
    manager.stop(&queued.session).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn cancelled_queued_spawn_is_dropped_without_starting_or_holding_its_checkout() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    let queue = manager.application.worker_queue.clone();
    let running = workers
        .create_worker(worker_request(
            false,
            WorkerCheckout::Existing(String::new()),
        ))
        .await
        .unwrap();
    let queued = workers
        .create_worker(worker_request(false, new_worker_checkout()))
        .await
        .unwrap();
    assert_eq!(queued.queued_ahead, Some(0));
    let checkout = manager.worktree_records().worktrees[0].clone();
    assert!(Path::new(&checkout.path).is_dir());

    manager
        .task_store()
        .cancel_tasks_async(
            crate::tasks::HOST,
            crate::tasks::HOST,
            std::slice::from_ref(&queued.task.id),
            true,
        )
        .await
        .unwrap();
    // A cancelled head needs no slot: it leaves even while the cap is full.
    workers.dispatch_queued().await;
    assert!(queue.is_empty());
    assert!(!manager.tmux.exists(&queued.session).await);
    assert!(manager.session_cfg(&queued.session).await.is_none());
    assert_eq!(
        task_status(&manager, &queued.task.id).await,
        crate::tasks::Status::Canceled
    );
    tokio::time::timeout(Duration::from_secs(20), async {
        while Path::new(&checkout.path).exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the queued spawn's new checkout is removed");
    manager.stop(&running.session).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn queued_spawn_rechecks_authority_when_its_slot_frees() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    let running = workers
        .create_worker(worker_request(
            true,
            WorkerCheckout::Existing(String::new()),
        ))
        .await
        .unwrap();
    let queued = workers
        .create_worker(worker_request(
            true,
            WorkerCheckout::Existing(String::new()),
        ))
        .await
        .unwrap();
    assert_eq!(queued.queued_ahead, Some(0));
    // The template the spawn named is gone by the time a slot frees.
    manager
        .application
        .templates
        .store_for_test()
        .write()
        .await
        .templates
        .clear();
    manager.stop(&running.session).await.unwrap();
    workers.dispatch_queued().await;

    assert!(manager.application.worker_queue.is_empty());
    assert!(!manager.tmux.exists(&queued.session).await);
    let task = manager
        .task_store()
        .task_any_async(&queued.task.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(task.status, crate::tasks::Status::Failed);
    let note = task.note.unwrap_or_default();
    assert!(note.contains("queued worker could not start"), "{note}");
    // A durable worker stays for diagnosis, like any failed start.
    assert!(manager.config().await.session(&queued.session).is_some());
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn a_finished_task_frees_its_slot_while_the_worker_keeps_running() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    let running = workers
        .create_worker(worker_request(
            true,
            WorkerCheckout::Existing(String::new()),
        ))
        .await
        .unwrap();
    let queued = workers
        .create_worker(worker_request(
            true,
            WorkerCheckout::Existing(String::new()),
        ))
        .await
        .unwrap();
    assert_eq!(queued.queued_ahead, Some(0));
    workers.dispatch_queued().await;
    assert!(!manager.tmux.exists(&queued.session).await);

    manager
        .task_store()
        // Task authority is the recipient's identity, not its session name.
        .update_task_async(
            &running.task.to_id,
            &running.session,
            &running.task.id,
            crate::tasks::Status::Done,
            None,
        )
        .await
        .unwrap();
    workers.dispatch_queued().await;
    // No stop: the finished durable worker stays up for follow-ups, without a slot.
    assert!(manager.tmux.exists(&running.session).await);
    assert!(manager.tmux.exists(&queued.session).await);
    assert!(manager.application.worker_queue.is_empty());
    manager.stop(&running.session).await.unwrap();
    manager.stop(&queued.session).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

async fn add_agent_caller(manager: &Arc<SessionRuntime>) {
    manager
        .config_authority
        .write()
        .await
        .sessions
        .push(SessionCfg {
            name: "caller".into(),
            project: "repo".into(),
            state_id: "caller-identity".into(),
            ..Default::default()
        });
}

fn agent_request() -> WorkerRequest {
    WorkerRequest {
        caller: "caller".into(),
        ..worker_request(false, WorkerCheckout::Existing(String::new()))
    }
}

#[tokio::test]
async fn queued_spawn_starts_with_the_parents_current_permissions() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    add_agent_caller(&manager).await;
    let running = workers
        .create_worker(worker_request(
            false,
            WorkerCheckout::Existing(String::new()),
        ))
        .await
        .unwrap();
    let queued = workers.create_worker(agent_request()).await.unwrap();
    assert_eq!(queued.queued_ahead, Some(0));
    let before = manager.session_cfg(&queued.session).await.unwrap();
    assert_eq!(before.parent_id, "caller-identity");
    assert_eq!(before.permissions, AgentPermissions::none());
    let denied = crate::config::PermissionScope::Deny;

    // The parent loses follow-up permission while its child waits.
    manager
        .config_authority
        .write()
        .await
        .sessions
        .iter_mut()
        .find(|session| session.name == "caller")
        .unwrap()
        .permissions
        .followup = denied;
    manager.stop(&running.session).await.unwrap();
    workers.dispatch_queued().await;

    assert!(manager.tmux.exists(&queued.session).await);
    let started = manager.session_cfg(&queued.session).await.unwrap();
    let expected = AgentPermissions {
        followup: denied,
        ..template_access(&manager).await
    };
    assert_eq!(started.permissions, expected);
    manager.stop(&queued.session).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

/// What the template gives a worker whose parent has at least as much.
async fn template_access(manager: &Arc<SessionRuntime>) -> AgentPermissions {
    let store = manager.application.templates.store_for_test().read().await;
    AgentPermissions {
        land: crate::config::ProjectScope::Deny,
        ..store.templates[0].defaults.permissions.clone()
    }
}

/// Takes the parent's follow-up permission away.
async fn narrow_caller(manager: &Arc<SessionRuntime>) {
    manager
        .config_authority
        .write()
        .await
        .sessions
        .iter_mut()
        .find(|session| session.name == "caller")
        .unwrap()
        .permissions
        .followup = crate::config::PermissionScope::Deny;
}

#[tokio::test]
async fn a_queued_worker_started_by_hand_gets_what_the_recheck_allows() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    let (running, queued) =
        queued_behind_running_with_delegation(&manager, &workers, Default::default()).await;
    narrow_caller(&manager).await;

    // The request itself settles the access: the worker never asks before it has it.
    let app = crate::application::Application::from_runtime(&manager);
    let path = crate::shared::protocol::routes::SESSION_START.replace(":name", &queued.session);
    let request = axum::http::Request::post(path)
        .extension(crate::credentials::Cap::Root)
        .extension(crate::api::RootGeneration(
            manager.config_authority.root_generation(),
        ))
        .body(axum::body::Body::empty())
        .unwrap();
    let reply = tower::ServiceExt::oneshot(crate::api::router(app), request)
        .await
        .unwrap();
    let status = reply.status();
    let body = axum::body::to_bytes(reply.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(
        status,
        axum::http::StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&body)
    );
    assert!(manager.tmux.exists(&queued.session).await);
    assert!(manager.application.worker_queue.is_empty());
    let started = manager.session_cfg(&queued.session).await.unwrap();
    let expected = AgentPermissions {
        followup: crate::config::PermissionScope::Deny,
        ..template_access(&manager).await
    };
    assert_eq!(started.permissions, expected);
    let saved = persisted_worker(&manager, &started.state_id).await;
    assert_eq!(saved.permissions, expected);

    manager.stop(&running.session).await.unwrap();
    manager.stop(&queued.session).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn a_queued_worker_started_by_hand_stays_without_access_when_the_recheck_refuses() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    let (running, queued) =
        queued_behind_running_with_delegation(&manager, &workers, Default::default()).await;
    // The parent may no longer spawn.
    manager
        .config_authority
        .write()
        .await
        .sessions
        .iter_mut()
        .find(|session| session.name == "caller")
        .unwrap()
        .permissions
        .spawn = crate::config::ProjectScope::Deny;

    // Any other way to start it is settled by the next dispatch.
    manager.start(&queued.session).await.unwrap();
    workers.dispatch_queued().await;
    assert!(manager.application.worker_queue.is_empty());
    assert!(manager.tmux.exists(&queued.session).await);
    let started = manager.session_cfg(&queued.session).await.unwrap();
    assert_eq!(started.permissions, AgentPermissions::none());

    manager.stop(&running.session).await.unwrap();
    manager.stop(&queued.session).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

/// A durable worker outlives its place in the queue, and its parent may start it then.
async fn starts_without_access(manager: &Arc<SessionRuntime>, queued: &WorkerSpawn) {
    assert!(manager.application.worker_queue.is_empty());
    let left = manager.session_cfg(&queued.session).await.unwrap();
    assert_eq!(left.permissions, AgentPermissions::none());
    let saved = persisted_worker(manager, &left.state_id).await;
    assert_eq!(saved.permissions, AgentPermissions::none());
    manager.start(&queued.session).await.unwrap();
    let started = manager.session_cfg(&queued.session).await.unwrap();
    assert_eq!(started.permissions, AgentPermissions::none());
    manager.stop(&queued.session).await.unwrap();
}

#[tokio::test]
async fn a_durable_worker_that_dispatch_refused_keeps_no_access() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    let (running, queued) =
        queued_behind_running_with_delegation(&manager, &workers, Default::default()).await;
    workers
        .set_access(&queued.session, &queued.task.id, AgentPermissions::full())
        .await
        .unwrap();
    manager
        .config_authority
        .write()
        .await
        .sessions
        .iter_mut()
        .find(|session| session.name == "caller")
        .unwrap()
        .permissions
        .spawn = crate::config::ProjectScope::Deny;
    manager.stop(&running.session).await.unwrap();
    workers.dispatch_queued().await;

    assert_eq!(
        task_status(&manager, &queued.task.id).await,
        crate::tasks::Status::Failed
    );
    starts_without_access(&manager, &queued).await;
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn a_durable_worker_whose_queued_task_was_canceled_keeps_no_access() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    let (running, queued) =
        queued_behind_running_with_delegation(&manager, &workers, Default::default()).await;
    workers
        .set_access(&queued.session, &queued.task.id, AgentPermissions::full())
        .await
        .unwrap();
    manager
        .task_store()
        .cancel_tasks_async(
            crate::tasks::HOST,
            crate::tasks::HOST,
            std::slice::from_ref(&queued.task.id),
            true,
        )
        .await
        .unwrap();
    workers.dispatch_queued().await;
    starts_without_access(&manager, &queued).await;

    // Out of the queue, the worker editor gives access as for any stopped worker.
    let read = AgentPermissions {
        board_access: crate::config::BoardAccess::Read,
        ..AgentPermissions::none()
    };
    workers
        .set_access(&queued.session, &queued.task.id, read.clone())
        .await
        .unwrap();
    let edited = manager.session_cfg(&queued.session).await.unwrap();
    assert_eq!(edited.permissions, read);
    manager.stop(&running.session).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn access_saved_after_the_queued_task_ended_limits_a_start_before_the_entry_is_dropped() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    let (running, queued) =
        queued_behind_running_with_delegation(&manager, &workers, Default::default()).await;
    manager
        .task_store()
        .cancel_tasks_async(
            crate::tasks::HOST,
            crate::tasks::HOST,
            std::slice::from_ref(&queued.task.id),
            true,
        )
        .await
        .unwrap();
    let read = AgentPermissions {
        board_access: crate::config::BoardAccess::Read,
        ..AgentPermissions::none()
    };
    workers
        .set_access(&queued.session, &queued.task.id, read.clone())
        .await
        .unwrap();
    let saved = manager.session_cfg(&queued.session).await.unwrap();
    assert_eq!(saved.permissions, read);

    // No dispatch has dropped the entry yet, so this start rechecks it.
    assert_eq!(manager.application.worker_queue.len(), 1);
    manager.start(&queued.session).await.unwrap();
    workers.settle_started(&queued.session).await;
    assert!(manager.application.worker_queue.is_empty());
    let started = manager.session_cfg(&queued.session).await.unwrap();
    assert_eq!(started.permissions, read);

    manager.stop(&running.session).await.unwrap();
    manager.stop(&queued.session).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn a_durable_worker_queued_before_a_restart_keeps_no_access() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    let (running, queued) =
        queued_behind_running_with_delegation(&manager, &workers, Default::default()).await;
    workers
        .set_access(&queued.session, &queued.task.id, AgentPermissions::full())
        .await
        .unwrap();

    // The next daemon has the saved configuration and an empty queue.
    let next = crate::session::test_manager(Config::load(manager.cfg_path()).await.unwrap());
    next.sync_from_config().await;
    assert!(next.application.worker_queue.is_empty());
    let restored = next.session_cfg(&queued.session).await.unwrap();
    assert!(restored.worker);
    assert_eq!(restored.permissions, AgentPermissions::none());

    manager.stop(&running.session).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn access_saved_during_the_wait_never_exceeds_the_recheck() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    let (running, queued) =
        queued_behind_running_with_delegation(&manager, &workers, Default::default()).await;
    workers
        .set_access(&queued.session, &queued.task.id, AgentPermissions::full())
        .await
        .unwrap();
    let waiting = manager.session_cfg(&queued.session).await.unwrap();
    assert_eq!(waiting.permissions, AgentPermissions::none());
    narrow_caller(&manager).await;
    manager.stop(&running.session).await.unwrap();
    workers.dispatch_queued().await;

    assert!(manager.tmux.exists(&queued.session).await);
    let started = manager.session_cfg(&queued.session).await.unwrap();
    let expected = AgentPermissions {
        followup: crate::config::PermissionScope::Deny,
        ..template_access(&manager).await
    };
    assert_eq!(started.permissions, expected);
    manager.stop(&queued.session).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

/// An agent parent and a template that may both spawn, with one running
/// worker filling the single slot and a durable agent-spawned worker queued behind it.
async fn queued_behind_running_with_delegation(
    manager: &Arc<SessionRuntime>,
    workers: &Workers,
    parent: crate::config::AgentPermissions,
) -> (WorkerSpawn, WorkerSpawn) {
    // A durable worker's record needs a persisted parent with a real identity.
    manager
        .edits()
        .add(SessionCfg {
            name: "caller".into(),
            project: "repo".into(),
            permissions: parent,
            ..Default::default()
        })
        .await
        .unwrap();
    manager
        .application
        .templates
        .store_for_test()
        .write()
        .await
        .templates[0]
        .defaults
        .permissions
        .spawn = crate::config::ProjectScope::Project;
    let running = workers
        .create_worker(worker_request(
            false,
            WorkerCheckout::Existing(String::new()),
        ))
        .await
        .unwrap();
    let queued = workers
        .create_worker(WorkerRequest {
            durable: true,
            ..agent_request()
        })
        .await
        .unwrap();
    assert_eq!(queued.queued_ahead, Some(0));
    (running, queued)
}

/// The durable worker's record as the session store persisted it.
async fn persisted_worker(manager: &Arc<SessionRuntime>, state_id: &str) -> SessionCfg {
    use crate::storage::{target::StorageBinding, workspace::Store};
    let settings = manager.cfg_path();
    let config = settings.parent().unwrap();
    let binding = StorageBinding::new(config, &config.join("data"), settings).unwrap();
    let records = Store::<SessionCfg>::load(&binding).await.unwrap();
    records.get(state_id).unwrap().clone()
}

#[tokio::test]
async fn queued_spawn_keeps_access_edits_within_the_parents_current_access() {
    use crate::config::BoardAccess;

    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    let (running, queued) =
        queued_behind_running_with_delegation(&manager, &workers, Default::default()).await;
    let offered = template_access(&manager).await;
    assert_eq!(offered.board_access, BoardAccess::Write);
    assert!(offered.spawn.allowed());

    // Root restricts the waiting worker; then its parent loses follow-up permission.
    let mut permissions = AgentPermissions {
        board_access: BoardAccess::Read,
        spawn: crate::config::ProjectScope::Deny,
        ..offered
    };
    workers
        .set_access(&queued.session, &queued.task.id, permissions.clone())
        .await
        .unwrap();
    let denied = crate::config::PermissionScope::Deny;
    manager
        .config_authority
        .write()
        .await
        .sessions
        .iter_mut()
        .find(|session| session.name == "caller")
        .unwrap()
        .permissions
        .followup = denied;
    manager.stop(&running.session).await.unwrap();
    workers.dispatch_queued().await;

    assert!(manager.tmux.exists(&queued.session).await);
    permissions.followup = denied;
    let started = manager.session_cfg(&queued.session).await.unwrap();
    assert_eq!(started.permissions, permissions);
    let saved = persisted_worker(&manager, &started.state_id).await;
    assert_eq!(saved.permissions, permissions);
    manager.stop(&queued.session).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn queued_spawn_edits_do_not_keep_access_the_template_later_narrowed() {
    use crate::config::BoardAccess;

    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    let (running, queued) =
        queued_behind_running_with_delegation(&manager, &workers, Default::default()).await;
    let offered = template_access(&manager).await;
    assert_eq!(offered.board_access, BoardAccess::Write);
    assert!(offered.spawn.allowed());

    // Root edits settings unrelated to what the template narrows next.
    let mut permissions = AgentPermissions {
        followup: crate::config::PermissionScope::Deny,
        ..offered
    };
    workers
        .set_access(&queued.session, &queued.task.id, permissions.clone())
        .await
        .unwrap();
    // The template turns board access and spawning off; the parent still allows both.
    {
        let mut store = manager.application.templates.store_for_test().write().await;
        let defaults = &mut store.templates[0].defaults;
        defaults.permissions.board_access = BoardAccess::Off;
        defaults.permissions.spawn = crate::config::ProjectScope::Deny;
    }
    manager.stop(&running.session).await.unwrap();
    workers.dispatch_queued().await;

    assert!(manager.tmux.exists(&queued.session).await);
    permissions.board_access = BoardAccess::Off;
    permissions.spawn = crate::config::ProjectScope::Deny;
    let started = manager.session_cfg(&queued.session).await.unwrap();
    assert_eq!(started.permissions, permissions);
    let saved = persisted_worker(&manager, &started.state_id).await;
    assert_eq!(saved.permissions, permissions);
    manager.stop(&queued.session).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn root_spawned_workers_start_without_the_templates_land_grant_queued_or_not() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    manager
        .application
        .templates
        .store_for_test()
        .write()
        .await
        .templates[0]
        .defaults
        .permissions
        .land = crate::config::ProjectScope::Project;
    let request = || worker_request(true, WorkerCheckout::Existing(String::new()));
    let immediate = workers.create_worker(request()).await.unwrap();
    let queued = workers.create_worker(request()).await.unwrap();
    assert_eq!(immediate.queued_ahead, None);
    assert_eq!(queued.queued_ahead, Some(0));
    manager.stop(&immediate.session).await.unwrap();
    workers.dispatch_queued().await;
    assert!(manager.tmux.exists(&queued.session).await);

    for spawned in [&immediate, &queued] {
        let live = manager.session_cfg(&spawned.session).await.unwrap();
        assert!(
            !live.permissions.land.allowed(),
            "{} may land",
            spawned.session
        );
        let persisted = persisted_worker(&manager, &live.state_id).await;
        assert!(
            !persisted.permissions.land.allowed(),
            "{} reloads with land",
            spawned.session
        );
    }
    manager.stop(&queued.session).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

const SPAWNER_FLOW: &str = "def main():\n    return 1\n\nflow(name=\"S\", on=start(), main=main)\n";

/// A flow `spawner` in `repo`, with one worker running and a one-shot worker its run spawned
/// within `limits` queued behind it.
async fn queued_run_spawn(
    manager: &Arc<SessionRuntime>,
    workers: &Workers,
    limits: crate::flows::api::decl::LimitsSpec,
) -> (WorkerSpawn, WorkerSpawn) {
    use crate::application::flows::{Flows, SaveRequest};
    use crate::application::workers::RunCaller;

    let app = crate::application::Application::from_runtime(manager);
    Flows::new(&app)
        .save(
            &crate::flows::access::Caller::Host,
            SaveRequest {
                project: "repo".into(),
                name: "spawner".into(),
                text: SPAWNER_FLOW.into(),
                test_text: None,
                base_hash: None,
                base_tests_hash: None,
            },
        )
        .await
        .unwrap();
    let project_id = manager
        .config_authority
        .snapshot()
        .await
        .project("repo")
        .unwrap()
        .id
        .clone();
    let running = workers
        .create_worker(worker_request(
            false,
            WorkerCheckout::Existing(String::new()),
        ))
        .await
        .unwrap();
    let run = RunCaller {
        label: "flow:spawner#r1".into(),
        project: "repo".into(),
        project_id,
        flow: "spawner".into(),
        limits: Some(limits),
        // As its step read them, before the queue: the dispatch reads its own.
        permissions: crate::flows::access::run_grant(&Default::default()).permissions,
    };
    let queued = workers
        .create_worker(WorkerRequest {
            caller: run.label.clone(),
            run: Some(run),
            ..worker_request(false, WorkerCheckout::Existing(String::new()))
        })
        .await
        .unwrap();
    assert_eq!(queued.queued_ahead, Some(0));
    // A run's worker is named after the flow and the template.
    assert_eq!(queued.session, "spawner-review");
    (running, queued)
}

#[tokio::test]
async fn a_queued_run_spawn_fails_when_its_flow_was_deleted() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    let (running, queued) =
        Box::pin(queued_run_spawn(&manager, &workers, Default::default())).await;
    let app = crate::application::Application::from_runtime(&manager);
    crate::application::flows::Flows::new(&app)
        .delete(&crate::flows::access::Caller::Host, "repo", "spawner")
        .await
        .unwrap();
    manager.stop(&running.session).await.unwrap();
    workers.dispatch_queued().await;

    assert!(manager.application.worker_queue.is_empty());
    assert!(!manager.tmux.exists(&queued.session).await);
    let task = manager
        .task_store()
        .task_any_async(&queued.task.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(task.status, crate::tasks::Status::Failed);
    let note = task.note.unwrap_or_default();
    assert!(note.contains("the flow was deleted"), "{note}");
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn a_queued_run_spawn_stays_queued_while_its_grant_cannot_be_read() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    let (running, queued) =
        Box::pin(queued_run_spawn(&manager, &workers, Default::default())).await;
    let app = crate::application::Application::from_runtime(&manager);
    // A busy host: the flow's check finds no free child, so its grant has no verdict.
    app.services.flows.set_children_unavailable(true);
    manager.stop(&running.session).await.unwrap();
    workers.dispatch_queued().await;

    assert_eq!(manager.application.worker_queue.len(), 1);
    assert!(!manager.tmux.exists(&queued.session).await);
    assert_eq!(
        task_status(&manager, &queued.task.id).await,
        crate::tasks::Status::Queued
    );
    // Once checks can run again, the next dispatch starts it.
    app.services.flows.set_children_unavailable(false);
    workers.dispatch_queued().await;
    assert!(manager.application.worker_queue.is_empty());
    assert!(manager.tmux.exists(&queued.session).await);
    manager.stop(&queued.session).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn a_queued_run_spawns_check_leaves_the_session_boundary_free() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    let (running, queued) =
        Box::pin(queued_run_spawn(&manager, &workers, Default::default())).await;
    let app = crate::application::Application::from_runtime(&manager);
    manager.stop(&running.session).await.unwrap();

    app.services.flows.forget_checks();
    let mut dispatch = None;
    let release = paused_at(&app.services.flows.check_pause, async {
        let workers = workers.clone();
        dispatch = Some(tokio::spawn(async move { workers.dispatch_queued().await }));
    })
    .await;
    // A delete takes the exclusive boundary, so it ends only if the check does not hold it.
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        crate::application::flows::Flows::new(&app).delete(
            &crate::flows::access::Caller::Host,
            "repo",
            "spawner",
        ),
    )
    .await
    .unwrap()
    .unwrap();
    release.notify_one();
    joined(dispatch.unwrap()).await;

    // The files changed under the check, so its answer starts nothing; the next tick reads
    // them again.
    assert_eq!(manager.application.worker_queue.len(), 1);
    assert!(!manager.tmux.exists(&queued.session).await);
    workers.dispatch_queued().await;
    assert!(manager.application.worker_queue.is_empty());
    assert_eq!(
        task_status(&manager, &queued.task.id).await,
        crate::tasks::Status::Failed
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn a_flow_repaired_during_a_queued_spawns_check_does_not_fail_it() {
    use crate::application::flows::{Flows, SaveRequest};

    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    let (running, queued) =
        Box::pin(queued_run_spawn(&manager, &workers, Default::default())).await;
    let app = crate::application::Application::from_runtime(&manager);
    let flows = Flows::new(&app);
    let host = crate::flows::access::Caller::Host;
    let save = |text: &str, replaced: &str| SaveRequest {
        project: "repo".into(),
        name: "spawner".into(),
        text: text.into(),
        test_text: None,
        base_hash: Some(crate::digest::sha256_hex(replaced)),
        base_tests_hash: None,
    };
    let library = "def helper():\n    return 1\n";
    flows
        .save(&host, save(library, SPAWNER_FLOW))
        .await
        .unwrap();
    manager.stop(&running.session).await.unwrap();

    app.services.flows.forget_checks();
    let mut dispatch = None;
    let release = paused_at(&app.services.flows.check_pause, async {
        let workers = workers.clone();
        dispatch = Some(tokio::spawn(async move { workers.dispatch_queued().await }));
    })
    .await;
    flows
        .save(&host, save(SPAWNER_FLOW, library))
        .await
        .unwrap();
    release.notify_one();
    joined(dispatch.unwrap()).await;

    // The refusal was the old version's, so the spawn waits for the next tick.
    assert_eq!(manager.application.worker_queue.len(), 1);
    workers.dispatch_queued().await;
    assert!(manager.tmux.exists(&queued.session).await);
    manager.stop(&queued.session).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn a_spawn_takes_the_policy_in_force_after_its_checkout_was_created() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root) = worker_runtime_fixture().await;
    add_agent_caller(&manager).await;
    let workers = Workers::new(&crate::application::Application::from_runtime(&manager));
    let mut operation = None;
    let release = paused_at(&manager.worktree_allocation_pause, async {
        operation = Some(tokio::spawn(async move {
            workers
                .create_worker(WorkerRequest {
                    checkout: new_worker_checkout(),
                    ..agent_request()
                })
                .await
        }));
    })
    .await;
    {
        let mut config = manager.config_authority.write().await;
        let caller = config
            .sessions
            .iter_mut()
            .find(|session| session.name == "caller")
            .unwrap();
        caller.permissions.flows = crate::config::ProjectScope::Deny;
        caller.state_id = "recreated-identity".into();
    }
    release.notify_one();
    let spawned = joined(operation.unwrap()).await.unwrap();

    let session = manager.session_cfg(&spawned.session).await.unwrap();
    assert_eq!(session.permissions.flows, crate::config::ProjectScope::Deny);
    assert_eq!(session.parent_id, "recreated-identity");
    assert_eq!(
        session.worktree,
        manager.worktree_records().worktrees[0].id,
        "the worker keeps the checkout created for it"
    );
    manager.stop(&spawned.session).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn a_spawn_refused_by_a_project_rename_removes_its_new_checkout() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root) = worker_runtime_fixture().await;
    let checkout = new_checkout_path(&*manager.config().await);
    let (operation, release) = spawn_paused_in_git(&manager, "builder").await;
    manager
        .config_authority
        .write()
        .await
        .projects
        .iter_mut()
        .find(|project| project.name == "repo")
        .unwrap()
        .name = "renamed".into();
    release.notify_one();
    let error = joined(operation).await.err().unwrap();
    assert!(
        format!("{error:#}").contains("no such project"),
        "{error:#}"
    );
    assert!(manager.worktree_records().worktrees.is_empty());
    assert!(!checkout.exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn a_project_keeps_its_name_while_workers_wait_in_it() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    let request = || worker_request(false, WorkerCheckout::Existing(String::new()));
    let running = workers.create_worker(request()).await.unwrap();
    let queued = workers.create_worker(request()).await.unwrap();
    manager.stop(&running.session).await.unwrap();

    let app = crate::application::Application::from_runtime(&manager);
    let projects = crate::application::projects::Projects::new(&app);
    let mut renamed = manager.config().await.project("repo").unwrap().clone();
    renamed.name = "renamed".into();
    let error = projects
        .update_project("repo", renamed.clone())
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("waiting for a free slot") && error.contains(&queued.session),
        "{error}"
    );

    workers.dispatch_queued().await;
    assert!(manager.tmux.exists(&queued.session).await);
    manager.stop(&queued.session).await.unwrap();
    projects.update_project("repo", renamed).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn a_queued_run_spawn_starts_within_its_runs_limits() {
    use crate::config::BoardAccess;

    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    let limits = crate::flows::api::decl::LimitsSpec {
        board: Some("read".into()),
        ..Default::default()
    };
    let (running, queued) = Box::pin(queued_run_spawn(&manager, &workers, limits)).await;
    let before = manager.session_cfg(&queued.session).await.unwrap();
    assert_eq!(before.permissions, AgentPermissions::none());
    manager.stop(&running.session).await.unwrap();
    workers.dispatch_queued().await;

    assert!(manager.tmux.exists(&queued.session).await);
    let started = manager.session_cfg(&queued.session).await.unwrap();
    assert_eq!(started.permissions.board_access, BoardAccess::Read);
    manager.stop(&queued.session).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn a_run_spawn_started_by_hand_waits_for_its_runs_grant() {
    use crate::config::BoardAccess;

    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    let limits = crate::flows::api::decl::LimitsSpec {
        board: Some("read".into()),
        ..Default::default()
    };
    let (running, queued) = Box::pin(queued_run_spawn(&manager, &workers, limits)).await;
    let app = crate::application::Application::from_runtime(&manager);
    let access = async || {
        let session = manager.session_cfg(&queued.session).await.unwrap();
        session.permissions
    };
    manager.start(&queued.session).await.unwrap();
    // The start holds the boundary, where the grant cannot be read.
    workers.settle_started(&queued.session).await;
    assert_eq!(access().await, AgentPermissions::none());
    app.services.flows.set_children_unavailable(true);
    workers.dispatch_queued().await;
    assert_eq!(manager.application.worker_queue.len(), 1);
    assert_eq!(access().await, AgentPermissions::none());

    app.services.flows.set_children_unavailable(false);
    workers.dispatch_queued().await;
    assert!(manager.application.worker_queue.is_empty());
    assert_eq!(access().await.board_access, BoardAccess::Read);
    manager.stop(&running.session).await.unwrap();
    manager.stop(&queued.session).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn queued_spawn_fails_when_its_parent_name_now_names_another_agent() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    add_agent_caller(&manager).await;
    let running = workers
        .create_worker(worker_request(
            false,
            WorkerCheckout::Existing(String::new()),
        ))
        .await
        .unwrap();
    let queued = workers.create_worker(agent_request()).await.unwrap();
    // Same name, different agent: no authority over the queued child.
    manager
        .config_authority
        .write()
        .await
        .sessions
        .iter_mut()
        .find(|session| session.name == "caller")
        .unwrap()
        .state_id = "impostor-identity".into();
    manager.stop(&running.session).await.unwrap();
    workers.dispatch_queued().await;

    assert!(!manager.tmux.exists(&queued.session).await);
    assert!(manager.application.worker_queue.is_empty());
    assert_eq!(
        task_status(&manager, &queued.task.id).await,
        crate::tasks::Status::Failed
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn a_worker_waiting_on_its_queued_child_frees_the_slot_for_it() {
    let Some(_) = isolated_worker_runtime() else {
        return;
    };
    let (manager, root, workers) = capped_worker_fixture(1).await;
    // The parent is itself a running worker that may spawn.
    let parent = workers
        .create_worker(worker_request(
            true,
            WorkerCheckout::Existing(String::new()),
        ))
        .await
        .unwrap();
    workers
        .set_access(&parent.session, &parent.task.id, Default::default())
        .await
        .unwrap();
    let child = workers
        .create_worker(WorkerRequest {
            caller: parent.session.clone(),
            ..worker_request(false, WorkerCheckout::Existing(String::new()))
        })
        .await
        .unwrap();
    assert_eq!(child.queued_ahead, None);
    assert!(manager.tmux.exists(&child.session).await);
    manager.stop(&child.session).await.unwrap();
    manager.stop(&parent.session).await.unwrap();
    std::fs::remove_dir_all(root).unwrap();
}
