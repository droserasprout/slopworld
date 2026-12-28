use super::*;
use crate::application::worktrees::Worktrees;
const TREE: &str = "1111111111111111";
const PROJECT: &str = "2222222222222222";
const SIBLING: &str = "3333333333333333";
const LEADING: &str = "4444444444444444";
#[tokio::test]
async fn allocation_record_failure_removes_only_newly_created_directories() {
    let manager = crate::session::test_manager(Config {
        projects: vec![ProjectCfg::at("repo", "/tmp").with_id(PROJECT)],
        ..Default::default()
    });
    let parent = manager.cfg_path().parent().unwrap().join("checkouts");
    let _fault = crate::paths::fail_writes(
        &manager
            .cfg_path()
            .parent()
            .unwrap()
            .join(format!("data/worktrees/{TREE}.toml")),
    );
    let mut prepared = PreparedWorktree {
        root: PathBuf::from("/tmp"),
        project: ProjectCfg::at("repo", "/tmp").with_id(PROJECT),
        branch: "new".into(),
        base: "base".into(),
        worktree: Worktree {
            id: TREE.into(),
            project_id: PROJECT.into(),
            repository: "/tmp/.git".into(),
            phase: crate::worktrees::WorktreePhase::Allocating,
            name: "new".into(),
            path: parent.join("new").to_string_lossy().into_owned(),
            managed: true,
            ..Default::default()
        },
        actor: Actor::Host,
    };
    let worktrees = Worktrees::new(&crate::application::Application::from_runtime(&manager));
    worktrees
        .record_allocation(&mut prepared)
        .await
        .unwrap_err();
    assert!(!parent.exists());
    assert!(manager.cfg_path().parent().unwrap().is_dir());
}
#[tokio::test]
async fn a_project_moved_after_inspection_records_no_worktree_of_its_old_repository() {
    let project = ProjectCfg::at("repo", "/tmp").with_id(PROJECT);
    let inspected = |project: &ProjectCfg, parent: &std::path::Path| PreparedWorktree {
        root: PathBuf::from("/tmp"),
        project: project.clone(),
        branch: "new".into(),
        base: "base".into(),
        worktree: Worktree {
            id: TREE.into(),
            project_id: PROJECT.into(),
            repository: "/tmp/.git".into(),
            phase: crate::worktrees::WorktreePhase::Allocating,
            name: "new".into(),
            path: parent.join("new").to_string_lossy().into_owned(),
            managed: true,
            ..Default::default()
        },
        actor: Actor::Host,
    };
    type Edit = fn(&mut ProjectCfg);
    let edits: [(Edit, bool); 3] = [
        (|p| p.dir = "/var/tmp".into(), false),
        (|p| p.worktree_root = "/var/tmp".into(), false),
        // Nothing the inspection read.
        (|p| p.instructions = "Be brief.".into(), true),
    ];
    for (edit, recorded) in edits {
        let mut current = project.clone();
        edit(&mut current);
        let manager = crate::session::test_manager(Config {
            projects: vec![current],
            ..Default::default()
        });
        let parent = manager.cfg_path().parent().unwrap().join("checkouts");
        let worktrees = Worktrees::new(&crate::application::Application::from_runtime(&manager));
        let result = worktrees
            .record_allocation(&mut inspected(&project, &parent))
            .await;
        assert_eq!(result.is_ok(), recorded, "{result:?}");
        assert_eq!(parent.exists(), recorded);
        assert_eq!(
            manager.worktree_records().worktrees.len(),
            usize::from(recorded)
        );
        if let Err(error) = result {
            assert!(error.to_string().contains("Try again"), "{error}");
        }
    }
}
#[tokio::test]
async fn failed_removal_commit_retains_intent_for_recovery_and_retry() {
    let manager = crate::session::test_manager(Config::default());
    let checkout = manager.cfg_path().parent().unwrap().join("deleted");
    std::fs::create_dir(&checkout).unwrap();
    let worktree = Worktree {
        id: TREE.into(),
        project_id: PROJECT.into(),
        name: "deleted".into(),
        repository: "/tmp/.git".into(),
        path: checkout.to_string_lossy().into_owned(),
        phase: crate::worktrees::WorktreePhase::Ready,
        managed: true,
        ..Default::default()
    };
    let sibling = Worktree {
        id: SIBLING.into(),
        project_id: PROJECT.into(),
        name: "sibling".into(),
        path: "/tmp/sibling".into(),
        repository: "/tmp/.git".into(),
        phase: crate::worktrees::WorktreePhase::Ready,
        ..Default::default()
    };
    let mut removal = WorktreeRemoval {
        project: ProjectCfg::default(),
        worktree: worktree.clone(),
        store: Store {
            worktrees: vec![sibling, worktree],
        },
        index: 1,
        actor: Actor::Host,
    };
    removal
        .record_intent(&Worktrees::new(
            &crate::application::Application::from_runtime(&manager),
        ))
        .await
        .unwrap();
    // Simulate Git deleting the checkout before the final catalog write fails.
    std::fs::remove_dir(&checkout).unwrap();
    let fault = crate::paths::fail_writes(
        &manager
            .cfg_path()
            .parent()
            .unwrap()
            .join(format!("data/worktrees/{TREE}.toml")),
    );
    removal
        .finish(
            &Worktrees::new(&crate::application::Application::from_runtime(&manager)),
            Ok(()),
        )
        .await
        .unwrap_err();
    let retained = manager.worktree_records();
    assert_eq!(retained.worktrees[0].id, SIBLING);
    assert_eq!(
        retained.worktrees[0].phase,
        crate::worktrees::WorktreePhase::Ready
    );
    assert_eq!(
        retained.worktrees[1].phase,
        crate::worktrees::WorktreePhase::Removing
    );
    drop(fault);

    Worktrees::new(&crate::application::Application::from_runtime(&manager))
        .recover_worktrees()
        .await
        .unwrap();
    let recovered = manager.worktree_records();
    assert_eq!(
        recovered.worktrees[1].phase,
        crate::worktrees::WorktreePhase::Error
    );
    let mut retry = WorktreeRemoval {
        project: ProjectCfg::default(),
        worktree: recovered.worktrees[1].clone(),
        store: recovered,
        index: 1,
        actor: Actor::Host,
    };
    retry
        .record_intent(&Worktrees::new(
            &crate::application::Application::from_runtime(&manager),
        ))
        .await
        .unwrap();
    retry
        .finish(
            &Worktrees::new(&crate::application::Application::from_runtime(&manager)),
            Ok(()),
        )
        .await
        .unwrap();
    let remaining = manager.worktree_records();
    assert_eq!(remaining.worktrees.len(), 1);
    assert_eq!(remaining.worktrees[0].id, SIBLING);
}

#[tokio::test]
async fn removing_a_worktree_publishes_the_projects_catalog() {
    let project = ProjectCfg::at("repo", "/tmp").with_id(PROJECT);
    let manager = crate::session::test_manager(Config {
        projects: vec![project.clone()],
        ..Default::default()
    });
    let checkout = manager.cfg_path().parent().unwrap().join("external");
    std::fs::create_dir(&checkout).unwrap();
    manager
        .save_worktrees(&Store {
            worktrees: vec![Worktree {
                id: TREE.into(),
                name: "external".into(),
                repository: "/tmp/.git".into(),
                project_id: project.id,
                path: checkout.to_string_lossy().into_owned(),
                phase: crate::worktrees::WorktreePhase::Ready,
                ..Default::default()
            }],
        })
        .await
        .unwrap();
    let application = crate::application::Application::from_runtime(&manager);
    let mut events = application.services.subscribe();
    Worktrees::new(&application)
        .remove_worktree("repo".into(), TREE.into(), Actor::Host)
        .await
        .unwrap();
    // Pushes coalesce, but the last one follows the removal and no longer lists it.
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        loop {
            let event = events.recv().await.unwrap();
            if let crate::application::Event::Projects { checkouts, .. } = event.event()
                && checkouts[0]
                    .worktrees
                    .iter()
                    .all(|view| view.worktree.id != TREE)
            {
                break;
            }
        }
    })
    .await
    .expect("other clients keep the removed checkout");
}

#[tokio::test]
async fn the_catalog_lists_each_projects_checkouts_main_first_in_project_order() {
    let manager = crate::session::test_manager(Config {
        projects: vec![
            ProjectCfg::at("repo", "/tmp").with_id(PROJECT),
            ProjectCfg::at("other", "/tmp/other").with_id(SIBLING),
        ],
        ..Default::default()
    });
    let record = |id: &str, project: &str, name: &str| Worktree {
        id: id.into(),
        project_id: project.into(),
        name: name.into(),
        path: format!("/tmp/{name}"),
        repository: "/tmp".into(),
        phase: crate::worktrees::WorktreePhase::Allocating,
        ..Default::default()
    };
    manager
        .save_worktrees(&Store {
            worktrees: vec![
                record(TREE, SIBLING, "of-other"),
                record(LEADING, PROJECT, "of-repo"),
                record("5555555555555555", "6666666666666666", "orphan"),
            ],
        })
        .await
        .unwrap();
    let application = crate::application::Application::from_runtime(&manager);
    let catalog = crate::application::projects::catalog(&application).await;
    let names: Vec<_> = catalog
        .projects
        .iter()
        .map(|p| p.config.name.as_str())
        .collect();
    assert_eq!(names, ["repo", "other"]);
    let listed: Vec<(&str, Vec<&str>)> = catalog
        .checkouts
        .iter()
        .map(|entry| {
            (
                entry.project.as_str(),
                entry
                    .worktrees
                    .iter()
                    .map(|view| view.worktree.id.as_str())
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        listed,
        [
            ("repo", vec!["main", LEADING]),
            ("other", vec!["main", TREE])
        ]
    );
    // One project's listing is the same rows the catalog carries for it.
    let repo = Worktrees::new(&application)
        .worktree_list("repo")
        .await
        .unwrap();
    let ids: Vec<_> = repo.iter().map(|view| view.worktree.id.as_str()).collect();
    assert_eq!(ids, ["main", LEADING]);
}

#[tokio::test]
async fn removal_deletes_the_checkout_with_no_session_boundary_held() {
    let project = ProjectCfg::at("repo", "/tmp").with_id(PROJECT);
    let manager = crate::session::test_manager(Config {
        projects: vec![project.clone()],
        ..Default::default()
    });
    let checkout = manager.cfg_path().parent().unwrap().join("external");
    std::fs::create_dir(&checkout).unwrap();
    manager
        .save_worktrees(&Store {
            worktrees: vec![
                Worktree {
                    id: LEADING.into(),
                    name: "leading".into(),
                    repository: "/tmp/.git".into(),
                    project_id: project.id.clone(),
                    path: checkout
                        .with_file_name("leading")
                        .to_string_lossy()
                        .into_owned(),
                    phase: crate::worktrees::WorktreePhase::Ready,
                    ..Default::default()
                },
                Worktree {
                    id: TREE.into(),
                    name: "external".into(),
                    repository: "/tmp/.git".into(),
                    project_id: project.id.clone(),
                    path: checkout.to_string_lossy().into_owned(),
                    phase: crate::worktrees::WorktreePhase::Ready,
                    ..Default::default()
                },
            ],
        })
        .await
        .unwrap();
    let (reached, release) = crate::test_support::pause(&manager.worktree_removal_pause);
    let worktrees = Worktrees::new(&crate::application::Application::from_runtime(&manager));
    let removal = tokio::spawn({
        let worktrees = worktrees.clone();
        async move {
            worktrees
                .remove_worktree("repo".into(), TREE.into(), Actor::Host)
                .await
        }
    });
    reached.notified().await;

    // The checkout stage: the claim is durable and every guard is released.
    let duration = std::time::Duration::from_secs(5);
    tokio::time::timeout(duration, manager.session_operation(async {}))
        .await
        .expect("an exclusive session operation waited for the checkout deletion");
    drop(
        tokio::time::timeout(duration, manager.workspace.worktrees.mutation.lock())
            .await
            .expect("the worktree gate was held across the checkout deletion"),
    );
    assert_eq!(
        manager.worktree_records().worktrees[1].phase,
        crate::worktrees::WorktreePhase::Removing
    );
    let second = worktrees
        .remove_worktree("repo".into(), TREE.into(), Actor::Host)
        .await
        .unwrap_err();
    assert!(
        format!("{second:#}").contains("already being removed"),
        "{second:#}"
    );
    // The catalog changes while the checkout is deleted: the record ahead of the claimed one
    // retires and another is appended, so the claimed record moves. The retirement finds it
    // by identity. (The store keeps retained records in order, so nothing can be inserted
    // ahead of it.)
    let mut store = manager.worktree_records();
    store.worktrees.retain(|tree| tree.id != LEADING);
    store.worktrees.push(Worktree {
        id: SIBLING.into(),
        name: "sibling".into(),
        repository: "/tmp/.git".into(),
        project_id: project.id.clone(),
        path: checkout
            .with_file_name("sibling")
            .to_string_lossy()
            .into_owned(),
        phase: crate::worktrees::WorktreePhase::Ready,
        ..Default::default()
    });
    manager.save_worktrees(&store).await.unwrap();

    release.notify_one();
    tokio::time::timeout(duration, removal)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let remaining = manager.worktree_records().worktrees;
    assert_eq!(remaining.len(), 1, "{remaining:?}");
    assert_eq!(remaining[0].id, SIBLING);
}

/// Each event names who started the operation: here a flow run creates the worktree,
/// so the run is its cause, and a scoped agent removes it.
#[tokio::test]
async fn creating_and_removing_a_worktree_append_their_events_once_saved() {
    use crate::flows::events::{Actor, Cause, EventKind, EventSource};
    let root = crate::worktrees::tests::repo();
    let project = ProjectCfg::at("repo", root.to_string_lossy().into_owned()).with_id(PROJECT);
    let manager = crate::session::test_manager(Config {
        projects: vec![project],
        ..Default::default()
    });
    let application = crate::application::Application::from_runtime(&manager);
    let run = Actor::Run {
        flow: "deliver".into(),
        run: "r1".into(),
    };
    let agent = Actor::Agent {
        id: "3333333333333333".into(),
        name: "lead".into(),
    };
    let created = Box::pin(
        Worktrees::new(&application).create_worktree(WorktreeRequest {
            project: "repo".into(),
            name: "feature".into(),
            actor: run.clone(),
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    Worktrees::new(&application)
        .remove_worktree("repo".into(), created.id.clone(), agent.clone())
        .await
        .unwrap();
    let events = application
        .services
        .flow_events
        .workspace
        .read_after(0, 10)
        .unwrap();
    let recorded: Vec<_> = events
        .into_iter()
        .map(|event| (event.project, event.actor, event.cause, event.kind))
        .collect();
    assert_eq!(
        recorded,
        [
            (
                PROJECT.to_owned(),
                run,
                Some(Cause {
                    flow: "deliver".into(),
                    run: "r1".into()
                }),
                EventKind::WorktreeCreated {
                    worktree: created.id.clone(),
                    name: "feature".into()
                }
            ),
            (
                PROJECT.to_owned(),
                agent,
                None,
                EventKind::WorktreeRemoved {
                    worktree: created.id,
                    name: "feature".into()
                }
            ),
        ]
    );
    std::fs::remove_dir_all(root).unwrap();
}
