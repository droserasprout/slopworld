//! Policy edits authorize existing identities immediately; old token scopes cannot bypass them.
use crate::config::{AgentPermissions, Config, SessionCfg};
use crate::credentials::{AgentCredential, Cap};
use crate::session::test_manager;

#[tokio::test]
async fn current_policy_selects_direct_workers_project_agents_or_all_and_denies_hosts() {
    let mut cfg = Config::default();
    let parent = SessionCfg::named("parent").in_project("repo");
    let child = SessionCfg {
        name: "child".into(),
        project: "repo".into(),
        worker: true,
        parent_id: parent.state_id.clone(),
        ..Default::default()
    };
    let grandchild = SessionCfg {
        name: "grandchild".into(),
        project: "repo".into(),
        worker: true,
        parent_id: child.state_id.clone(),
        ..Default::default()
    };
    cfg.sessions = vec![
        parent,
        child,
        grandchild,
        SessionCfg::named("peer").in_project("repo"),
        SessionCfg::named("outside").in_project("elsewhere"),
    ];
    let manager = test_manager(cfg);
    let cap = Cap::Scoped(AgentCredential {
        grantor: "parent".into(),
        revoked: Default::default(),
    });
    for (scope, allowed) in [
        ("deny", vec![]),
        ("own_workers", vec!["child"]),
        ("project_agents", vec!["child", "grandchild", "peer"]),
        ("all_agents", vec!["child", "grandchild", "peer", "outside"]),
        ("deny", vec![]),
    ] {
        let worktrees = match scope {
            "deny" => "deny",
            "all_agents" => "all",
            _ => "project",
        };
        let permissions: AgentPermissions = serde_json::from_value(serde_json::json!({
            "followup": scope, "cancel": scope, "terminal": scope, "lifecycle": scope, "delete": scope,
            "worktrees": worktrees
        })).unwrap();
        manager.config_authority.write().await.sessions[0].permissions = permissions;
        for name in ["child", "grandchild", "peer", "outside"] {
            let expected = allowed.contains(&name);
            let actions = manager.worker_access(&cap, name).await;
            assert_eq!(actions.is_some_and(|access| access.followup), expected);
            assert_eq!(actions.is_some_and(|access| access.cancel), expected);
            assert_eq!(
                manager.terminal_cap_ok(&cap, name).await,
                expected,
                "terminal {scope} {name}"
            );
            assert_eq!(
                manager.worker_lifecycle_ok(&cap, name).await,
                expected,
                "lifecycle {scope} {name}"
            );
            assert_eq!(
                manager.delete_agent_ok(&cap, name).await,
                expected,
                "delete {scope} {name}"
            );
        }
        assert_eq!(
            serde_json::json!(manager.worktree_scope(&cap).await),
            worktrees
        );
        assert!(!manager.delete_agent_ok(&cap, "parent").await);
        assert!(manager.worker_diagnostics_ok(&cap, "child").await);
    }
}

#[tokio::test]
async fn replacement_parent_identity_does_not_inherit_own_worker_permissions() {
    let parent = SessionCfg::named("parent");
    let child = SessionCfg {
        name: "child".into(),
        worker: true,
        parent_id: parent.state_id.clone(),
        ..Default::default()
    };
    let manager = test_manager(Config {
        sessions: vec![parent, child],
        ..Default::default()
    });
    let cap = Cap::Scoped(AgentCredential {
        grantor: "parent".into(),
        revoked: Default::default(),
    });
    // The default project scope covers an own worker outside the parent's project too.
    assert!(manager.worker_access(&cap, "child").await.unwrap().followup);
    manager.config_authority.write().await.sessions[0].state_id = "replacement".into();
    assert!(manager.worker_access(&cap, "child").await.is_none());
}

#[tokio::test]
async fn slopworld_control_reaches_every_session_whatever_the_saved_permissions_say() {
    let mut controller = SessionCfg::named("controller").in_project("repo");
    controller.permissions = AgentPermissions::unstated();
    controller.allow.insert("slopworld".into(), true);
    let worker = SessionCfg {
        worker: true,
        allow: controller.allow.clone(),
        permissions: AgentPermissions::unstated(),
        ..SessionCfg::named("worker").in_project("repo")
    };
    let manager = test_manager(Config {
        sessions: vec![
            controller,
            worker,
            SessionCfg::named("outside").in_project("elsewhere"),
        ],
        ..Default::default()
    });
    let mut host = crate::session::Live::new(SessionCfg::named("shell"));
    host.role = crate::session::SessionRole::HostShell;
    manager.live.write().await.insert("shell".into(), host);
    let cap = |name: &str| {
        Cap::Scoped(AgentCredential {
            grantor: name.into(),
            revoked: Default::default(),
        })
    };
    let control = cap("controller");
    for name in ["outside", "shell"] {
        assert!(manager.terminal_cap_ok(&control, name).await, "{name}");
        assert!(manager.worker_lifecycle_ok(&control, name).await, "{name}");
        assert!(!manager.cap_ok(&cap("worker"), name).await, "{name}");
    }
    assert!(manager.delete_agent_ok(&control, "outside").await);
    assert!(!manager.delete_agent_ok(&control, "controller").await);
    assert_eq!(
        manager.land_scope(&control).await,
        crate::config::ProjectScope::All
    );
    assert_eq!(
        manager.land_scope(&cap("worker")).await,
        crate::config::ProjectScope::Deny
    );
    // Turning the switch off leaves the saved permissions, and a revoked token nothing.
    if let Cap::Scoped(grant) = &control {
        grant
            .revoked
            .store(true, std::sync::atomic::Ordering::Release);
    }
    assert!(!manager.administers(&control).await);
    manager.config_authority.write().await.sessions[0]
        .allow
        .clear();
    assert!(!manager.administers(&cap("controller")).await);
    assert!(!manager.cap_ok(&cap("controller"), "outside").await);
}
