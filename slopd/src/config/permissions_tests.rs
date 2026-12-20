//! Board selection follows project identity and is bounded by the spawning caller.
use super::*;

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
        land: true,
        worktrees: true,
        ..AgentPermissions::default()
    };
    let worker = granted.clone().intersect(&granted, "project");
    assert!(worker.worktrees);
    assert!(!worker.land, "a worker must not land its own work");
}

#[test]
fn flow_access_narrows_and_host_commands_are_never_inherited() {
    let parent = AgentPermissions {
        flows: FlowAccess::Project,
        host_commands: ["vm-live".into()].into(),
        ..Default::default()
    };
    let template = AgentPermissions {
        flows: FlowAccess::Own,
        host_commands: ["vm-live".into()].into(),
        ..Default::default()
    };
    let inherited = template.intersect(&parent, "project");
    assert_eq!(inherited.flows, FlowAccess::Own);
    assert!(inherited.host_commands.is_empty());
    let parsed: AgentPermissions =
        serde_json::from_str(r#"{"flows":"project","host_commands":["vm-live"]}"#).unwrap();
    assert_eq!(parsed.flows, FlowAccess::Project);
    assert_eq!(AgentPermissions::default().flows, FlowAccess::Deny);
}
