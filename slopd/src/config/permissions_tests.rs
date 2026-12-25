//! Board selection follows project identity and is bounded by the spawning caller.
use super::*;

#[test]
fn a_new_agent_reaches_its_project_and_an_unstated_permission_stays_narrow() {
    let new = AgentPermissions::default();
    for scope in [
        new.followup,
        new.cancel,
        new.terminal,
        new.lifecycle,
        new.delete,
    ] {
        assert_eq!(scope, PermissionScope::ProjectAgents);
    }
    for scope in [new.worktrees, new.land, new.flows] {
        assert_eq!(scope, ProjectScope::Project);
    }
    // A record or request that leaves some out never gets the wider defaults for them.
    let partial: AgentPermissions = serde_json::from_str(r#"{"board_access":"read"}"#).unwrap();
    assert_eq!(
        partial,
        AgentPermissions {
            board_access: BoardAccess::Read,
            ..AgentPermissions::unstated()
        }
    );
    assert_eq!(partial.followup, PermissionScope::OwnWorkers);
    assert_eq!(partial.delete, PermissionScope::Deny);
    assert_eq!(partial.land, ProjectScope::Deny);
}

#[test]
fn saved_switches_read_as_the_agents_project() {
    let saved: AgentPermissions = toml::from_str("worktrees = true\nland = false").unwrap();
    assert_eq!(saved.worktrees, ProjectScope::Project);
    assert_eq!(saved.land, ProjectScope::Deny);
    let scoped: AgentPermissions =
        toml::from_str("worktrees = \"all\"\nland = \"project\"").unwrap();
    assert_eq!(scoped.worktrees, ProjectScope::All);
    assert_eq!(scoped.landing(), ProjectScope::Project, "the narrower one");
    toml::from_str::<AgentPermissions>("land = \"everything\"").unwrap_err();
}

#[test]
fn all_is_the_widest_scope_and_a_ceiling_narrows_it() {
    let all = AgentPermissions {
        delete: PermissionScope::AllAgents,
        flows: ProjectScope::All,
        ..Default::default()
    };
    let worker = all
        .clone()
        .intersect(&AgentPermissions::default(), "project");
    assert_eq!(worker.delete, PermissionScope::ProjectAgents);
    assert_eq!(worker.flows, ProjectScope::Project);
    assert_eq!(
        all.clone().intersect(&all, "project").delete,
        PermissionScope::AllAgents
    );
}

#[test]
fn omitted_settings_default_to_write_on_the_current_project() {
    let permissions: AgentPermissions = serde_json::from_str("{}").unwrap();
    assert_eq!(permissions.board_access, BoardAccess::Write);
    assert!(permissions.sees_board("one", Some("one")));
    assert!(!permissions.sees_board("one", Some("two")));
    assert!(!permissions.sees_board("root", None));
}

#[test]
fn worker_visibility_intersects_explicit_and_dynamic_project_selections() {
    let parent = AgentPermissions {
        board_access: BoardAccess::Read,
        visible_boards: ["root".into(), "shared".into()].into(),
        ..Default::default()
    };
    let template = AgentPermissions {
        board_access: BoardAccess::Admin,
        own_project_board: false,
        visible_boards: ["project".into(), "shared".into(), "outside".into()].into(),
        ..Default::default()
    };
    for (child, ceiling) in [(template.clone(), &parent), (parent.clone(), &template)] {
        let inherited = child.intersect(ceiling, "project");
        assert_eq!(inherited.board_access, BoardAccess::Read);
        assert!(!inherited.own_project_board);
        assert_eq!(
            inherited.visible_boards,
            ["project".into(), "shared".into()].into()
        );
    }
}

#[test]
fn spawned_workers_never_inherit_land() {
    let granted = AgentPermissions {
        land: ProjectScope::All,
        worktrees: ProjectScope::All,
        ..AgentPermissions::default()
    };
    let worker = granted.clone().intersect(&granted, "project");
    assert_eq!(worker.worktrees, ProjectScope::All);
    assert_eq!(
        worker.land,
        ProjectScope::Deny,
        "a worker must not land its own work"
    );
}

#[test]
fn flow_access_narrows() {
    let allowed = AgentPermissions {
        flows: ProjectScope::Project,
        ..Default::default()
    };
    let denied = AgentPermissions::unstated();
    assert_eq!(denied.flows, ProjectScope::Deny);
    let inherits = |template: &AgentPermissions, parent: &AgentPermissions| {
        template.clone().intersect(parent, "project").flows
    };
    assert_eq!(inherits(&allowed, &allowed), ProjectScope::Project);
    assert_eq!(inherits(&allowed, &denied), ProjectScope::Deny);
    assert_eq!(inherits(&denied, &allowed), ProjectScope::Deny);
    let parsed: AgentPermissions = serde_json::from_str(r#"{"flows":"project"}"#).unwrap();
    assert_eq!(parsed.flows, ProjectScope::Project);
}
