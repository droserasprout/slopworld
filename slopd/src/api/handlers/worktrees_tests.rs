use super::*;
use crate::application::workers::Workers;

#[tokio::test]
async fn worker_base_preview_uses_selected_callers_distinct_worktree_head() {
    use crate::application::worktrees::WorktreeRequest;
    use crate::worktrees::git;
    let (sessions, root, main) = crate::application::workers::tests::allocation_fixture();
    let manager = crate::application::Application::from_runtime(&sessions);
    let worktrees = Worktrees::new(&manager);
    let caller_tree = worktrees
        .create_worktree(WorktreeRequest {
            project: "repo".into(),
            name: "caller-tree".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let caller_path = std::path::Path::new(&caller_tree.path);
    crate::test_support::run_git(
        caller_path,
        &["commit", "--quiet", "--allow-empty", "-m", "caller commit"],
    );
    let main_head = git(&main, &["rev-parse", "HEAD"]).await.unwrap();
    let caller_head = git(caller_path, &["rev-parse", "HEAD"]).await.unwrap();
    assert_ne!(main_head, caller_head);
    sessions
        .register_temporary_worker(&crate::config::SessionCfg {
            name: "caller".into(),
            project: "repo".into(),
            worktree: caller_tree.id,
            ..Default::default()
        })
        .await;

    for (caller, base, expected) in [
        ("caller", "", &caller_head),
        (crate::tasks::HOST, "", &main_head),
        ("caller", "HEAD", &main_head),
    ] {
        let mut headers = HeaderMap::new();
        headers.insert(
            crate::shared::protocol::SESSION_HEADER,
            caller.parse().unwrap(),
        );
        let Proto(preview) = preview_worktree(
            State(manager.clone()),
            Extension(Cap::Root),
            headers,
            Proto(wire::CreateWorktreeReq {
                project: "repo".into(),
                base: Some(base.into()),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
        assert_eq!(&preview.commit, expected);
        // Worker creation uses this same resolution before allocating its checkout.
        assert_eq!(
            preview.commit,
            worktrees.worktree_base(caller, "repo", base).await.unwrap()
        );
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn root_worktree_listing_does_not_require_an_agent_caller() {
    use crate::config::{Config, HostTerminalCfg, ProjectCfg};
    let manager = crate::application::test_application(Config {
        projects: vec![ProjectCfg::at("repo", "/tmp")],
        host_terminals: vec![HostTerminalCfg {
            name: "shell".into(),
            autostart: false,
            ..Default::default()
        }],
        ..Default::default()
    });
    manager.sessions.sync_from_config().await;
    // Worker ownership must still reject the same host terminal.
    assert!(
        Workers::new(&manager)
            .worker_project("shell", "repo")
            .await
            .unwrap_err()
            .to_string()
            .contains("A host terminal cannot own a worker")
    );
    for caller in [None, Some("host"), Some("shell"), Some("missing-session")] {
        let mut headers = HeaderMap::new();
        if let Some(caller) = caller {
            headers.insert(
                crate::shared::protocol::SESSION_HEADER,
                caller.parse().unwrap(),
            );
        }
        let Proto(reply) = list_worktrees(
            State(manager.clone()),
            Extension(Cap::Root),
            headers,
            Query(ListWorktreesQuery {
                project: "repo".into(),
                changes: false,
            }),
        )
        .await
        .unwrap();
        assert_eq!(reply.worktrees.len(), 1);
        assert_eq!(reply.worktrees[0].id, "main");
    }
}

#[tokio::test]
async fn pending_relocation_remains_listable_with_storage_only_recovery_evidence() {
    use crate::config::{Config, ProjectCfg};
    use crate::worktrees::{RelocationIntent, Store, Worktree, WorktreePhase};
    let manager = crate::application::test_application(Config {
        projects: vec![ProjectCfg::at("repo", "/tmp").with_id("1111111111111111")],
        ..Default::default()
    });
    let source = manager
        .sessions
        .cfg_path()
        .parent()
        .unwrap()
        .join("missing-source");
    let destination = manager
        .sessions
        .cfg_path()
        .parent()
        .unwrap()
        .join("missing-destination");
    let evidence = format!("Inspect {} and {}", source.display(), destination.display());
    manager
        .sessions
        .save_worktrees(&Store {
            worktrees: vec![Worktree {
                id: "2222222222222222".into(),
                project_id: "1111111111111111".into(),
                name: "tree".into(),
                path: source.to_str().unwrap().into(),
                repository: "/tmp/repo/.git".into(),
                phase: WorktreePhase::Relocating,
                error: evidence.clone(),
                relocation: Some(RelocationIntent {
                    source: source.to_str().unwrap().into(),
                    destination: destination.to_str().unwrap().into(),
                }),
                ..Default::default()
            }],
        })
        .await
        .unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(
        crate::shared::protocol::SESSION_HEADER,
        "host".parse().unwrap(),
    );
    let Proto(reply) = list_worktrees(
        State(manager.clone()),
        Extension(Cap::Root),
        headers,
        Query(ListWorktreesQuery {
            project: "repo".into(),
            changes: false,
        }),
    )
    .await
    .unwrap();
    let pending = reply
        .worktrees
        .iter()
        .find(|w| w.id == "2222222222222222")
        .unwrap();
    assert_eq!(pending.phase, "relocating");
    assert_eq!(pending.error, evidence);
    assert_eq!(pending.path, source.to_str().unwrap());
    assert!(
        manager.sessions.worktree_records().worktrees[0]
            .relocation
            .is_some()
    );
}

#[tokio::test]
async fn scoped_worktree_requests_cannot_cross_projects_or_register_host_paths() {
    use crate::config::{Config, ProjectCfg, SessionCfg};
    let manager = crate::application::test_application(Config {
        projects: vec![
            ProjectCfg::at("own", "/tmp"),
            ProjectCfg::at("other", "/tmp"),
        ],
        sessions: vec![SessionCfg::named("caller").in_project("own")],
        ..Default::default()
    });
    let cap = || Cap::scoped("caller");
    let result = list_worktrees(
        State(manager.clone()),
        Extension(cap()),
        {
            let mut headers = HeaderMap::new();
            headers.insert(
                crate::shared::protocol::SESSION_HEADER,
                "host".parse().unwrap(),
            );
            headers
        },
        Query(ListWorktreesQuery {
            project: "other".into(),
            changes: false,
        }),
    )
    .await;
    assert_eq!(result.unwrap_err().0, StatusCode::BAD_REQUEST);
    let result = Box::pin(create_worktree(
        State(manager.clone()),
        Extension(cap()),
        None,
        HeaderMap::new(),
        Proto(wire::CreateWorktreeReq {
            project: "own".into(),
            path: Some("/tmp/another-checkout".into()),
            ..Default::default()
        }),
    ))
    .await;
    assert_eq!(result.unwrap_err().0, StatusCode::FORBIDDEN);
    assert!(manager.sessions.worktree_records().worktrees.is_empty());
}

#[tokio::test]
async fn only_root_may_delete_external_files_or_force_a_removal() {
    use crate::config::{AgentPermissions, Config, ProjectCfg, ProjectScope, SessionCfg};
    let manager = crate::application::test_application(Config {
        projects: vec![ProjectCfg::at("own", "/tmp")],
        sessions: vec![SessionCfg {
            name: "caller".into(),
            project: "own".into(),
            permissions: AgentPermissions {
                worktrees: ProjectScope::Project,
                ..Default::default()
            },
            ..Default::default()
        }],
        ..Default::default()
    });
    manager.sessions.sync_from_config().await;
    let cap = || Cap::scoped("caller");
    let remove = |cap: Cap, delete_files: bool, delete_branch: bool, force: bool| {
        let mut headers = HeaderMap::new();
        headers.insert(
            crate::shared::protocol::SESSION_HEADER,
            "caller".parse().unwrap(),
        );
        remove_worktree(
            State(manager.clone()),
            Extension(cap),
            None,
            headers,
            Path("missing".into()),
            Query(RemoveWorktreeQuery {
                project: "own".into(),
                delete_files,
                delete_branch,
                force,
            }),
        )
    };
    for (delete_files, force) in [(true, false), (false, true)] {
        let refusal = remove(cap(), delete_files, false, force).await.unwrap_err();
        assert_eq!(refusal.0, StatusCode::FORBIDDEN);
    }
    // Admitted requests reach the catalog, which has no such worktree.
    for (cap, delete_files, force) in [(cap(), false, false), (Cap::Root, true, true)] {
        let refusal = remove(cap, delete_files, true, force).await.unwrap_err();
        assert_eq!(refusal.0, StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
async fn land_needs_the_land_permission_and_overrides_need_root() {
    use crate::config::{AgentPermissions, Config, ProjectCfg, ProjectScope, SessionCfg};
    let agent = |name: &str, land: ProjectScope| SessionCfg {
        name: name.into(),
        project: "own".into(),
        permissions: AgentPermissions {
            worktrees: ProjectScope::Project,
            land,
            ..Default::default()
        },
        ..Default::default()
    };
    let manager = crate::application::test_application(Config {
        projects: vec![ProjectCfg::at("own", "/tmp")],
        sessions: vec![
            agent("plain", ProjectScope::Deny),
            agent("lander", ProjectScope::Project),
        ],
        ..Default::default()
    });
    manager.sessions.sync_from_config().await;
    let land = |grantor: &str, request: wire::LandReq| {
        let mut headers = HeaderMap::new();
        headers.insert(
            crate::shared::protocol::SESSION_HEADER,
            grantor.parse().unwrap(),
        );
        Box::pin(land_worktree(
            State(manager.clone()),
            Extension(Cap::scoped(grantor)),
            None,
            headers,
            Path("missing".into()),
            Proto(wire::LandReq {
                project: "own".into(),
                ..request
            }),
        ))
    };
    let denied = land("plain", wire::LandReq::default()).await.unwrap_err();
    assert_eq!(denied.0, StatusCode::FORBIDDEN);
    for request in [
        wire::LandReq {
            force_checklist: true,
            ..Default::default()
        },
        wire::LandReq {
            force_review: true,
            ..Default::default()
        },
    ] {
        let refusal = land("lander", request).await.unwrap_err();
        assert_eq!(refusal.0, StatusCode::FORBIDDEN);
    }
    // Admitted: the catalog has no such worktree.
    let missing = land("lander", wire::LandReq::default()).await.unwrap_err();
    assert_eq!(missing.0, StatusCode::BAD_REQUEST);
    assert!(missing.1.0.error.contains("missing"), "{:?}", missing.1.0);

    // The permission goes while the land waits for another one.
    let turn = manager.workspace.worktrees.landing.lock().await;
    let revoke = async {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let mut config = manager.config_authority.write().await;
        config
            .sessions
            .iter_mut()
            .find(|session| session.name == "lander")
            .unwrap()
            .permissions
            .land = ProjectScope::Deny;
        drop(config);
        drop(turn);
    };
    let (revoked, ()) = tokio::join!(land("lander", wire::LandReq::default()), revoke);
    let revoked = revoked.unwrap_err().1.0;
    assert!(revoked.error.contains("Landing is denied"), "{revoked:?}");
}

#[tokio::test]
async fn worktree_and_land_scopes_decide_which_projects_an_agent_reaches() {
    use crate::config::{AgentPermissions, Config, ProjectCfg, ProjectScope, SessionCfg};
    use ProjectScope::{All, Deny, Project};
    let manager = crate::application::test_application(Config {
        projects: vec![
            ProjectCfg::at("own", "/tmp"),
            ProjectCfg::at("other", "/tmp"),
        ],
        sessions: vec![SessionCfg {
            name: "caller".into(),
            project: "own".into(),
            ..Default::default()
        }],
        ..Default::default()
    });
    manager.sessions.sync_from_config().await;
    let cap = Cap::scoped("caller");
    // Admitted requests reach the catalog, which has no such worktree.
    let admitted = |error: &str| error.contains("missing");
    for (worktrees, land, project, removes, lands) in [
        (Project, Project, "own", true, true),
        (Project, All, "other", false, false),
        (All, Project, "other", true, false),
        (All, All, "other", true, true),
        (Deny, All, "own", false, false),
    ] {
        manager.config_authority.write().await.sessions[0].permissions = AgentPermissions {
            worktrees,
            land,
            ..Default::default()
        };
        let case = format!("{worktrees:?} {land:?} {project}");
        let removed = remove_worktree(
            State(manager.clone()),
            Extension(cap.clone()),
            None,
            HeaderMap::new(),
            Path("missing".into()),
            Query(RemoveWorktreeQuery {
                project: project.into(),
                delete_files: false,
                delete_branch: false,
                force: false,
            }),
        )
        .await
        .unwrap_err();
        assert_eq!(admitted(&removed.1.0.error), removes, "remove {case}");
        let landed = Box::pin(land_worktree(
            State(manager.clone()),
            Extension(cap.clone()),
            None,
            HeaderMap::new(),
            Path("missing".into()),
            Proto(wire::LandReq {
                project: project.into(),
                ..Default::default()
            }),
        ))
        .await
        .unwrap_err();
        assert_eq!(admitted(&landed.1.0.error), lands, "land {case}");

        // What the request was admitted with is asked again before anything changes.
        let recheck = manage_admission(&manager, &cap, None, "caller", project);
        assert_eq!(recheck().await.is_ok(), removes, "recheck {case}");
        let recheck = land_admission(&manager, &cap, None, "caller", project);
        assert_eq!(recheck().await.is_ok(), lands, "land recheck {case}");
        // Reading stays open in the agent's own project.
        assert_eq!(
            readable_project(&manager, &cap, "caller", project)
                .await
                .is_ok(),
            project == "own" || worktrees == All,
            "read {case}"
        );
    }
}

#[tokio::test]
async fn a_listing_reads_changes_and_drift_only_when_asked() {
    use crate::application::worktrees::WorktreeRequest;
    let (sessions, root, main) = crate::application::workers::tests::allocation_fixture();
    let manager = crate::application::Application::from_runtime(&sessions);
    let tree = Worktrees::new(&manager)
        .create_worktree(WorktreeRequest {
            project: "repo".into(),
            name: "tree".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let path = std::path::Path::new(&tree.path);
    // Equal commits made within a second would share a hash.
    for (checkout, message) in [(path, "one"), (path, "two"), (main.as_path(), "three")] {
        let commit = ["commit", "--quiet", "--allow-empty", "-m", message];
        crate::test_support::run_git(checkout, &commit);
    }
    std::fs::write(path.join("new.txt"), "new").unwrap();
    let list = async |changes| {
        let query = ListWorktreesQuery {
            project: "repo".into(),
            changes,
        };
        let Proto(reply) = list_worktrees(
            State(manager.clone()),
            Extension(Cap::Root),
            HeaderMap::new(),
            Query(query),
        )
        .await
        .unwrap();
        reply.worktrees
    };
    assert!(list(false).await.iter().all(|row| row.changes.is_none()));
    let rows = list(true).await;
    // The main checkout has no branch to compare with.
    assert_eq!(rows[0].changes.as_ref().unwrap().drift, None);
    let changes = rows[1].changes.as_ref().unwrap();
    assert_eq!((changes.files, changes.truncated), (1, false));
    let drift = changes.drift.as_ref().unwrap();
    assert_eq!((drift.ahead, drift.behind), (2, 1));

    // Git would answer for the repository around an empty directory or behind a link.
    std::fs::remove_dir_all(path).unwrap();
    assert_eq!(list(true).await[1].changes, None);
    std::fs::create_dir(path).unwrap();
    assert!(crate::git::status(path).await.unwrap().is_some());
    assert_eq!(list(true).await[1].changes, None);
    std::fs::remove_dir(path).unwrap();
    std::os::unix::fs::symlink(&main, path).unwrap();
    assert_eq!(list(true).await[1].changes, None);
    assert!(list(true).await[0].changes.is_some());
    std::fs::remove_dir_all(root).unwrap();
}
