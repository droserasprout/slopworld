use super::*;

#[test]
fn project_paths_keep_config_and_daemon_expansion_separate() {
    let config = crate::config::ProjectCfg::at("repo", "~/repo");
    let expected = dirs::home_dir().unwrap().join("repo");
    let view = ProjectView::from(config.clone());
    let wire = serde_json::to_value(&view).unwrap();
    assert_eq!(wire["name"], "repo");
    assert_eq!(wire["dir"], "~/repo");
    assert_eq!(wire["expanded_dir"], expected.to_string_lossy().as_ref());
    assert!(wire.get("config").is_none());
    assert!(
        serde_json::to_value(config)
            .unwrap()
            .get("expanded_dir")
            .is_none()
    );
    let event = crate::application::Event::Projects {
        projects: vec![view],
        checkouts: Vec::new(),
        revision: 0,
    }
    .to_protobuf()
    .unwrap();
    let crate::shared::wire::event::Payload::Projects(projects) = event.payload.unwrap() else {
        panic!("expected projects event")
    };
    let project = &projects.projects[0];
    assert_eq!(project.name.as_deref(), Some("repo"));
    assert_eq!(project.dir.as_deref(), Some("~/repo"));
    assert_eq!(
        project.expanded_dir.as_deref(),
        Some(expected.to_string_lossy().as_ref())
    );
}

#[test]
fn temp_projects_settle_on_a_path_under_the_root() {
    let mut p = ProjectCfg {
        name: "scratch pad".into(),
        temp: true,
        ..Default::default()
    };
    settle(&mut p);
    assert_eq!(p.dir, "/tmp/slopworld/scratch-pad");

    p.dir = "/home/you/git/repo".into();
    settle(&mut p);
    assert_eq!(p.dir, "/tmp/slopworld/scratch-pad");

    let mut plain = ProjectCfg::at("repo", "/home/you/git/repo");
    settle(&mut plain);
    assert_eq!(plain.dir, "/home/you/git/repo");
}

#[test]
fn project_removal_requires_explicit_checkout_removal_and_preserves_other_projects() {
    let mut cfg = Config {
        projects: vec![
            ProjectCfg::named("repo").with_id("stable"),
            ProjectCfg::named("legacy"),
        ],
        ..Default::default()
    };
    let mut records = Store::default();
    records.worktrees.push(Worktree {
        project_id: "stable".into(),
        ..Default::default()
    });
    assert!(
        check_removal(&cfg, &records, "repo")
            .unwrap_err()
            .to_string()
            .contains("explicitly")
    );
    check_removal(&cfg, &records, "legacy").unwrap();
    check_removal(&cfg, &records, "missing").unwrap();
    assert!(remove(&mut cfg, "missing").is_err());
    assert_eq!(cfg.projects.len(), 2);
    records.worktrees.clear();
    check_removal(&cfg, &records, "repo").unwrap();
    remove(&mut cfg, "repo").unwrap();
    assert_eq!(list(&cfg)[0].config.name, "legacy");
}

#[test]
fn replacement_preserves_identity_and_updates_agent_and_shell_references() {
    let mut cfg = Config {
        projects: vec![ProjectCfg::at("old", "/tmp").with_id("identity")],
        sessions: vec![crate::config::SessionCfg::named("agent").in_project("old")],
        host_terminals: vec![crate::config::HostTerminalCfg {
            name: "shell".into(),
            project: "old".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let replacement = ProjectReplacement::prepare(
        &cfg,
        "old",
        ProjectCfg::at("new", "/tmp").with_id("untrusted"),
    )
    .unwrap();
    replacement.apply(&mut cfg).unwrap();
    assert_eq!(cfg.projects[0].id, "identity");
    assert_eq!(cfg.projects[0].name, "new");
    assert_eq!(cfg.sessions[0].project, "new");
    assert_eq!(cfg.host_terminals[0].project, "new");
}

#[test]
fn replacement_rejects_collisions_and_replaced_source_identity() {
    let mut cfg = Config {
        projects: ["old", "occupied"]
            .into_iter()
            .map(|name| ProjectCfg::at(name, "/tmp").with_id(name))
            .collect(),
        ..Default::default()
    };
    let candidate = |name: &str| ProjectCfg::at(name, "/tmp");
    assert!(ProjectReplacement::prepare(&cfg, "old", candidate("occupied")).is_err());
    let replacement = ProjectReplacement::prepare(&cfg, "old", candidate("new")).unwrap();
    cfg.projects[0].id = "replacement".into();
    assert!(replacement.apply(&mut cfg).is_err());
    assert_eq!(cfg.projects[0].name, "old");
    assert_eq!(cfg.projects[0].id, "replacement");
}

#[test]
fn worker_timer_project_references_follow_renames_and_block_removal() {
    let project = ProjectCfg::at("repo", "/repo");
    let mut cfg = Config {
        projects: vec![project.clone()],
        library: vec![crate::config::LibraryItemCfg {
            name: "Review timer".into(),
            kind: crate::config::LibraryItemKind::Timer,
            timer: Some(crate::config::TimerCfg {
                action: "worker".into(),
                project: "repo".into(),
                ..Default::default()
            }),
            ..Default::default()
        }],
        ..Default::default()
    };
    assert!(
        remove(&mut cfg, "repo")
            .unwrap_err()
            .to_string()
            .contains("Review timer")
    );
    let renamed = ProjectCfg {
        name: "renamed".into(),
        ..project
    };
    ProjectReplacement::prepare(&cfg, "repo", renamed)
        .unwrap()
        .apply(&mut cfg)
        .unwrap();
    assert_eq!(cfg.library[0].timer.as_ref().unwrap().project, "renamed");
    assert!(remove(&mut cfg, "renamed").is_err());
    cfg.library.clear();
    remove(&mut cfg, "renamed").unwrap();
}

#[test]
fn catalog_pushes_coalesce_requests_made_during_a_build_into_one_more_build() {
    let push = CatalogPush::default();
    assert!(push.claim(), "the first request starts a build");
    assert!(push.take_request());
    // Three changes land while the build inspects checkouts: none starts another build.
    assert!(!push.claim());
    assert!(!push.claim());
    assert!(!push.claim());
    assert!(
        push.take_request(),
        "one more build covers every request it missed"
    );
    assert!(!push.take_request(), "the build ends once it has caught up");
    assert!(push.claim(), "a later request starts a new build");
}

#[tokio::test]
async fn publish_pushes_the_catalog_with_checkouts_after_returning() {
    let dir = tempfile::tempdir().unwrap();
    let app = crate::application::test_application(Config {
        projects: vec![
            ProjectCfg::at("repo", dir.path().to_str().unwrap()).with_id("2222222222222222"),
        ],
        ..Default::default()
    });
    let mut events = app.services.subscribe();
    publish(&app).await;
    publish(&app).await;
    let event = tokio::time::timeout(std::time::Duration::from_secs(10), events.recv())
        .await
        .unwrap()
        .unwrap();
    let crate::application::Event::Projects {
        projects,
        checkouts,
        ..
    } = event.event()
    else {
        panic!("expected the projects push")
    };
    assert_eq!(projects.len(), 1);
    assert_eq!(checkouts.len(), 1);
    assert_eq!(checkouts[0].project, "repo");
    assert_eq!(checkouts[0].worktrees[0].worktree.id, "main");
    assert_eq!(
        checkouts[0].worktrees[0].worktree.path,
        dir.path().to_str().unwrap()
    );
}

/// Catalog builds number themselves in the order they observe checkouts: a build asked
/// for while another inspects waits for it, so its higher revision is also the later view.
#[tokio::test]
async fn catalog_builds_run_one_at_a_time_in_revision_order() {
    let dir = tempfile::tempdir().unwrap();
    let app = crate::application::test_application(Config {
        projects: vec![
            ProjectCfg::at("repo", dir.path().to_str().unwrap()).with_id("2222222222222222"),
        ],
        ..Default::default()
    });
    let reached = std::sync::Arc::new(tokio::sync::Notify::new());
    let release = std::sync::Arc::new(tokio::sync::Notify::new());
    *app.services.projects_push.pause.lock().unwrap() = Some((reached.clone(), release.clone()));
    let build = |app: crate::application::Application| {
        tokio::spawn(async move { catalog(&app).await.revision })
    };
    // The first build is numbered, then stalls as a slow inspection would.
    let slow = build(app.clone());
    reached.notified().await;
    let next = build(app.clone());
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(!next.is_finished(), "a build overtook one still inspecting");
    release.notify_one();
    let slow = slow.await.unwrap();
    assert!(slow > 0);
    assert_eq!(next.await.unwrap(), slow + 1);
}
