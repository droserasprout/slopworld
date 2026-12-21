use super::*;
use crate::config::{DnsConfig, Limits};
use std::collections::BTreeSet;

fn template(name: &str) -> AgentTemplate {
    serde_json::from_value(serde_json::json!({
        "name": name,
        "defaults": {
            "cmd": "codex --full-auto",
            "sandbox": [],
            "persistent_tmp": true,
            "network": "private",
            "dns": {"mode": "resolved"},
            "limits": {"memory_mb": 1024, "pids": 64, "nofile": 128, "cpu_pct": 75},
            "autostart": true,
            "auto_resume": true
        }
    }))
    .unwrap()
}

#[test]
fn worker_policy_round_trips_exact_template_names() {
    let config = crate::config::WorkerPolicy {
        templates: BTreeSet::from(["review".to_string(), "team-review".to_string()]),
        ..Default::default()
    };
    let loaded: crate::config::WorkerPolicy =
        toml::from_str(&toml::to_string(&config).unwrap()).unwrap();
    assert_eq!(loaded.templates, config.templates);
}

#[test]
fn worker_instantiates_template_and_only_replaces_child_metadata() {
    let template = template("worker");
    let child = worker_session_from_template(&template, "caller-worker".into(), "repo", "caller");

    assert_eq!(child.name, "caller-worker");
    assert!(!child.state_id.is_empty());
    assert!(child.worker);
    assert_eq!(child.parent, "caller");
    assert!(child.task_id.is_empty());
    assert_eq!(child.project, "repo");
    assert_eq!(child.cmd.as_deref(), Some("codex --full-auto"));
    assert!(child.sandbox.is_empty());
    assert!(child.persistent_tmp);
    assert_eq!(child.network, NetworkMode::Private);
    assert_eq!(child.dns, DnsConfig::Resolved);
    assert_eq!(
        child.limits,
        Limits {
            memory_mb: Some(1024),
            pids: Some(64),
            nofile: Some(128),
            cpu_pct: Some(75),
        }
    );
    assert!(!child.autostart);
    assert!(!child.auto_resume);
}

#[test]
fn worker_task_uses_caller_as_parent_metadata() {
    let dir = std::env::temp_dir().join(format!(
        "slopd-worker-attribution-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join("config.toml");
    let mut tasks = crate::tasks::Tasks::load(&config).unwrap();
    let task = tasks
        .create_worker(
            "caller".into(),
            "caller-worker".into(),
            "inspect the build".into(),
            "caller".into(),
            false,
        )
        .unwrap();

    assert_eq!(task.from, "caller");
    assert_eq!(task.to, "caller-worker");
    let worker = task.worker.unwrap();
    assert_eq!(worker.parent, "caller");
    assert!(!worker.durable);
    drop(std::fs::remove_dir_all(dir));
}

#[test]
fn worker_inherits_extra_arguments_from_selected_template() {
    let mut selected = template("reviewer");
    selected.defaults.args = Some("--model 'two words'".into());
    let worker = worker_session_from_template(&selected, "worker".into(), "repo", "caller");
    assert_eq!(worker.args, selected.defaults.args);
    assert_eq!(
        Config::default().command_of(&worker),
        "codex --full-auto --model 'two words'"
    );
}

#[test]
fn project_policy_rejects_missing_host_and_unscoped_callers() {
    let cfg = Config {
        projects: vec![crate::config::ProjectCfg::named("repo")],
        ..Default::default()
    };
    for (context, requested, expected) in [
        (Caller::Missing, "repo", "no such caller"),
        (Caller::HostTerminal, "repo", "host terminal"),
        (
            Caller::Agent {
                permissions: Default::default(),
                identity: "parent-id".into(),
                policy: Default::default(),
                project: " ".into(),
            },
            "repo",
            "no project context",
        ),
        (Caller::Root, "", "needs a project context"),
        (Caller::Root, "absent", "no such worker project"),
        (
            Caller::Agent {
                permissions: Default::default(),
                identity: "parent-id".into(),
                policy: Default::default(),
                project: "other".into(),
            },
            "repo",
            "only in project other",
        ),
    ] {
        let error = project(&cfg, "caller", &context, requested).unwrap_err();
        assert!(error.to_string().contains(expected), "{error:#}");
    }
    assert_eq!(
        project(
            &cfg,
            "caller",
            &Caller::Agent {
                permissions: Default::default(),
                identity: "parent-id".into(),
                policy: Default::default(),
                project: " repo ".into()
            },
            " "
        )
        .unwrap(),
        "repo"
    );
}

#[test]
fn template_policy_checks_identity_scope_and_exact_allowlist_before_lookup() {
    let templates = vec![template("review"), template("team-review")];
    for (context, requested, expected) in [
        (Caller::Root, "", "needs a template"),
        (Caller::Missing, "review", "no such caller"),
        (Caller::HostTerminal, "review", "host terminal"),
        (
            Caller::Agent {
                permissions: Default::default(),
                identity: "parent-id".into(),
                policy: Default::default(),
                project: "other".into(),
            },
            "review",
            "cannot use project",
        ),
        (
            Caller::Agent {
                permissions: Default::default(),
                identity: "parent-id".into(),
                policy: Default::default(),
                project: "repo".into(),
            },
            "team-review",
            "cannot spawn workers",
        ),
        (Caller::Root, "deleted", "no such agent template"),
    ] {
        let error = super::template("caller", &context, "repo", requested, &templates).unwrap_err();
        assert!(error.to_string().contains(expected), "{error:#}");
    }
    assert_eq!(
        super::template("caller", &Caller::Root, "repo", "team-review", &templates)
            .unwrap()
            .name,
        "team-review"
    );
}

#[tokio::test]
async fn allocation_failure_returns_inside_the_worker_request_boundary() {
    let manager = crate::session::test_manager(crate::config::Config::default());
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        manager
            .configuration()
            .session_request(NewWorktree::allocate(
                manager.clone(),
                Worktrees::new(&crate::application::Application::from_runtime(&manager)),
                crate::application::worktrees::WorktreeRequest {
                    project: "missing".into(),
                    ..Default::default()
                },
            )),
    )
    .await
    .expect("allocation must not wait for its own request boundary");
    let error = result
        .err()
        .expect("missing project must reject allocation");
    assert!(error.to_string().contains("no project missing"));
}

#[tokio::test]
async fn cancelled_worker_request_cleans_up_its_unattached_new_worktree() {
    let project_id = crate::storage_id::draft_identity();
    let manager = crate::session::test_manager(crate::config::Config {
        projects: vec![
            crate::config::ProjectCfg::at(
                "repo",
                std::env::temp_dir().to_string_lossy().into_owned(),
            )
            .with_id(project_id.clone()),
        ],
        ..Default::default()
    });
    manager
        .save_worktrees(&crate::worktrees::Store {
            worktrees: vec![crate::worktrees::Worktree {
                id: "1111111111111111".into(),
                name: "new-tree".into(),
                path: "/tmp/new-tree".into(),
                repository: "/tmp/.git".into(),
                project_id,
                phase: crate::worktrees::WorktreePhase::Ready,
                ..Default::default()
            }],
        })
        .await
        .unwrap();
    drop(NewWorktree {
        worktrees: Worktrees::new(&crate::application::Application::from_runtime(&manager)),
        project: "repo".into(),
        id: Some("1111111111111111".into()),
        actor: crate::flows::events::Actor::Host,
    });
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            if manager.worktree_records().worktrees.is_empty() {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("canceled request left an unattached worktree registered");
}
pub(crate) fn allocation_fixture() -> (Arc<SessionRuntime>, std::path::PathBuf, std::path::PathBuf)
{
    let root = std::env::temp_dir().join(format!("slopd-regression-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let main = root.join("repo");
    std::fs::create_dir(&main).unwrap();
    for args in [
        vec!["init", "-q"],
        vec!["commit", "-q", "--allow-empty", "-m", "initial"],
    ] {
        assert!(
            crate::test_support::git()
                .arg("-C")
                .arg(&main)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let project = crate::config::ProjectCfg::at("repo", main.to_string_lossy())
        .with_id(crate::storage_id::draft_identity());
    let manager = crate::session::test_manager(crate::config::Config {
        projects: vec![project],
        ..Default::default()
    });
    (manager, root, main)
}

#[tokio::test]
async fn allocation_and_rollback_complete_inside_the_worker_request_boundary() {
    let (manager, root, _) = allocation_fixture();
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        manager.configuration().session_request(async {
            let (id, mut owned) = NewWorktree::allocate(
                manager.clone(),
                Worktrees::new(&crate::application::Application::from_runtime(&manager)),
                crate::application::worktrees::WorktreeRequest {
                    project: "repo".into(),
                    name: "allocated".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            let worktrees = manager.worktree_records();
            assert_eq!(worktrees.worktrees.len(), 1);
            let checkout = &worktrees.worktrees[0];
            assert_eq!(checkout.id, id);
            assert!(std::path::Path::new(&checkout.path).is_dir());
            owned.rollback().await;
            assert!(manager.worktree_records().worktrees.is_empty());
            assert!(!std::path::Path::new(&checkout.path).exists());
        }),
    )
    .await
    .expect("allocation must inherit the worker request boundary");
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn cancellation_during_allocation_rolls_back_checkout_and_registration() {
    let (manager, root, main) = allocation_fixture();
    let checkout =
        crate::worktrees::project_root(&manager.config().await.projects[0]).join("canceled");
    let mut events = manager.application.subscribe();
    manager
        .configuration()
        .session_request(async {
            let allocation = NewWorktree::allocate(
                manager.clone(),
                Worktrees::new(&crate::application::Application::from_runtime(&manager)),
                crate::application::worktrees::WorktreeRequest {
                    project: "repo".into(),
                    name: "canceled".into(),
                    ..Default::default()
                },
            );
            let mut allocation = Box::pin(allocation);
            assert!(futures::poll!(allocation.as_mut()).is_pending());
            // The owned task has inherited this request's boundary. Cancel before yielding
            // to it so allocation and rollback must finish after the handler disappears.
            drop(allocation);
        })
        .await;
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        // Creation publishes a project snapshot before dropping its abandoned result.
        loop {
            if matches!(
                events.recv().await.unwrap().event(),
                crate::application::Event::Projects { .. }
            ) {
                break;
            }
        }
        while !manager.worktree_records().worktrees.is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("abandoned allocation must finish rollback");
    assert!(!checkout.exists());
    let listed = crate::worktrees::git(&main, &["worktree", "list", "--porcelain"])
        .await
        .unwrap();
    assert!(!listed.contains(checkout.to_str().unwrap()));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn shell_templates_cannot_spawn_workers() {
    // The worker prompt typed into a shell runs its backticked slopctl commands (SW-460).
    use crate::config::ProjectCfg;
    let cfg = Config {
        projects: vec![ProjectCfg::at("repo", "/tmp")],
        ..Default::default()
    };
    let request = |template: &str| WorkerRequest {
        name: String::new(),
        caller: crate::tasks::HOST.into(),
        project: "repo".into(),
        template: template.into(),
        body: "check the build".into(),
        durable: true,
        checkout: WorkerCheckout::Existing(String::new()),
        options: Default::default(),
        run: None,
    };
    let mut by_cmd = template("bash-line");
    by_cmd.defaults.cmd = Some("bash".into());
    let mut by_preset = template("bash-preset");
    by_preset.defaults.cmd = None;
    by_preset.defaults.command = Some("bash".into());
    let templates = vec![by_cmd, by_preset, template("codex")];
    for shell in ["bash-line", "bash-preset"] {
        let error = prepare(&cfg, &Caller::Root, &templates, request(shell))
            .err()
            .unwrap_or_else(|| panic!("{shell} spawned a worker"))
            .to_string();
        assert!(error.contains("runs a shell"), "{error}");
    }
    prepare(&cfg, &Caller::Root, &templates, request("codex")).unwrap();
}

#[test]
fn spawn_captures_policy_intersection_and_blocks_recursive_delegation_by_default() {
    use crate::config::{ProjectCfg, WorkerPolicy};
    let cfg = Config {
        projects: vec![ProjectCfg::at("repo", "/tmp")],
        ..Default::default()
    };
    let mut worker_template = template("review");
    worker_template.defaults.workers.enabled = true;
    let templates = vec![worker_template];
    let prepare_with = |policy: WorkerPolicy| {
        prepare(
            &cfg,
            &Caller::Agent {
                permissions: Default::default(),
                project: "repo".into(),
                identity: "stable-parent".into(),
                policy,
            },
            &templates,
            WorkerRequest {
                name: String::new(),
                caller: "parent".into(),
                project: "repo".into(),
                template: "review".into(),
                body: "review".into(),
                durable: true,
                checkout: WorkerCheckout::Existing(String::new()),
                options: Default::default(),
                run: None,
            },
        )
    };
    let first = prepare_with(WorkerPolicy {
        enabled: true,
        ..Default::default()
    })
    .unwrap()
    .session;
    assert_eq!(first.parent_id, "stable-parent");
    assert!(!first.workers.enabled);
    let policy = WorkerPolicy {
        enabled: true,
        recursive: true,
        all_templates: false,
        templates: ["review".into()].into(),
    };
    let second = prepare_with(policy.clone()).unwrap().session;
    assert!(second.workers.enabled);
    assert_eq!(
        second.permissions,
        crate::config::AgentPermissions::default(),
        "worker authority is its own policy"
    );
    assert!(!second.workers.all_templates);
    assert_eq!(second.workers.templates, policy.templates);
    assert!(
        !first.workers.enabled,
        "later policy cannot rewrite an existing relationship"
    );
    assert!(
        prepare_with(WorkerPolicy {
            enabled: false,
            ..policy.clone()
        })
        .is_err()
    );
    assert!(
        prepare_with(WorkerPolicy {
            templates: Default::default(),
            ..policy
        })
        .is_err()
    );
}

#[tokio::test]
async fn timer_worker_task_renders_prompt_with_allocated_identity_before_startup() {
    let app = crate::application::test_application(Config::default());
    let workers = Workers::new(&app);
    let config = Config {
        projects: vec![crate::config::ProjectCfg::at("repo", "/repo").with_id("1000000000000001")],
        library: vec![
            crate::config::LibraryItemCfg::named("Review")
                .with_text("Review {{ project }} in {{ directory }} as {{ agent }}"),
        ],
        ..Default::default()
    };
    let session =
        worker_session_from_template(&template("review"), "".into(), "repo", crate::tasks::HOST);
    // The accepted runtime lacks the project, forcing startup failure after task commit.
    let sessions = app.sessions.clone();
    app.sessions
        .owned_session_operation(async move {
            let name = sessions
                .reserve_worker_name("repo", crate::tasks::HOST, "")
                .await
                .unwrap();
            workers
                .commit_worker(SpawnPlan {
                    request: WorkerRequest {
                        name: String::new(),
                        caller: crate::tasks::HOST.into(),
                        project: "repo".into(),
                        template: "review".into(),
                        body: "unused".into(),
                        durable: false,
                        checkout: WorkerCheckout::Existing(String::new()),
                        options: Default::default(),
                        run: None,
                    },
                    name,
                    session,
                    caller: crate::tasks::HOST.into(),
                    body: "unused".into(),
                    durable: false,
                    checkout: None,
                    context: WorkerCommitContext {
                        config: std::sync::Arc::new(config),
                        prompt: Some("Review".into()),
                    },
                })
                .await
        })
        .await
        .unwrap_err();
    let tasks = app.sessions.task_store().all_tasks_async().await.unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(
        tasks[0].body,
        format!("Review repo in /repo as {}", tasks[0].to)
    );
    assert_eq!(tasks[0].status, crate::tasks::Status::Failed);
    // The worker was not registered when its task was created: the plan named its project.
    assert_eq!(tasks[0].project_id, "1000000000000001");
}

fn slot_task(id: &str, from: &str, to: &str, status: &str, worker: bool) -> crate::tasks::Task {
    let mut task = serde_json::json!({
        "id": id, "from": from, "to": to, "from_id": from, "to_id": to,
        "body": "work", "status": status, "note": null, "history": [],
        "created_ms": 1, "updated_ms": 1,
    });
    if worker {
        task["worker"] = serde_json::json!({"session": to, "parent": from, "durable": true});
    }
    serde_json::from_value(task).unwrap()
}

fn slot_row(identity: &str, task: &str) -> crate::session::RunningWorker {
    crate::session::RunningWorker {
        identity: identity.into(),
        task: task.into(),
    }
}

#[test]
fn only_workers_with_open_tasks_and_no_open_children_occupy_slots() {
    let tasks = [
        slot_task("t-working", "host", "a", "working", true),
        slot_task("t-done", "host", "b", "done", true),
        slot_task("t-canceled", "host", "c", "canceled", true),
        slot_task("t-parent", "host", "d", "accepted", true),
        // d waits on its own child, which may be queued behind d's slot.
        slot_task("t-child", "d", "e", "queued", true),
        slot_task("t-old-child", "a", "f", "done", true),
    ];
    let rows = [
        slot_row("a", "t-working"),
        slot_row("b", "t-done"),
        slot_row("c", "t-canceled"),
        slot_row("d", "t-parent"),
        // A task addressed to another identity does not make this row busy.
        slot_row("g", "t-working"),
    ];
    assert_eq!(occupied(&rows, &tasks), 1);
    // A follow-up that reopens a finished task counts its worker again.
    let mut reopened = tasks.to_vec();
    reopened[1].status = crate::tasks::Status::Queued;
    assert_eq!(occupied(&rows, &reopened), 2);
}

#[test]
fn worker_takes_the_template_switches_and_profile_whoever_spawns_it() {
    use crate::config::ProjectCfg;
    use std::collections::BTreeMap;
    let cfg = Config {
        projects: vec![ProjectCfg::at("repo", "/tmp")],
        ..Default::default()
    };
    let mut worker_template = template("review");
    worker_template.defaults.allow =
        BTreeMap::from([("containers".to_string(), true), ("ssh".to_string(), false)]);
    worker_template.defaults.profile = Some("work".into());
    let templates = vec![worker_template];
    let template_allow =
        BTreeMap::from([("containers".to_string(), true), ("ssh".to_string(), false)]);
    let request = || WorkerRequest {
        name: String::new(),
        caller: "parent".into(),
        project: "repo".into(),
        template: "review".into(),
        body: "review".into(),
        durable: true,
        checkout: WorkerCheckout::Existing(String::new()),
        options: Default::default(),
        run: None,
    };
    let from_agent = prepare(
        &cfg,
        &Caller::Agent {
            permissions: Default::default(),
            project: "repo".into(),
            identity: "stable-parent".into(),
            policy: crate::config::WorkerPolicy {
                enabled: true,
                all_templates: true,
                ..Default::default()
            },
        },
        &templates,
        request(),
    )
    .unwrap()
    .session;
    assert_eq!(from_agent.allow, template_allow, "the template's switches");
    assert_eq!(from_agent.profile, "work");

    let from_root = prepare(&cfg, &Caller::Root, &templates, request())
        .unwrap()
        .session;
    assert_eq!(from_root.allow, template_allow);
    assert_eq!(from_root.profile, "work");
}

#[test]
fn a_queued_run_spawn_takes_permissions_and_policy_from_one_grant() {
    use crate::config::{AgentPermissions, BoardAccess, WorkerPolicy};
    // Spawned while its owner could write the board and spawn every template.
    let run = RunCaller {
        label: "flow:spawner#r1".into(),
        project: "repo".into(),
        project_id: "p".into(),
        flow: "spawner".into(),
        owner: crate::flows::events::Actor::Host,
        limits: Some(crate::flows::api::decl::LimitsSpec::default()),
        permissions: AgentPermissions {
            board_access: BoardAccess::Write,
            ..AgentPermissions::default()
        },
        policy: WorkerPolicy {
            enabled: true,
            all_templates: true,
            ..WorkerPolicy::default()
        },
    };
    // The grant read at dispatch: one owner's permissions and policy, both narrower.
    let grant = crate::flows::engine::host::Grant {
        permissions: AgentPermissions {
            board_access: BoardAccess::Read,
            ..AgentPermissions::default()
        },
        host_commands: Vec::new(),
        workers: WorkerPolicy::default(),
    };
    let current = run.granted(grant.clone());
    assert_eq!(current.permissions, grant.permissions);
    assert_eq!(current.policy, grant.workers);
    assert!(!current.policy.allows("review"));
    assert_eq!(
        (current.label, current.project_id, current.flow),
        (run.label, run.project_id, run.flow)
    );
}
