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
    for scope in [new.spawn, new.worktrees, new.land, new.flows] {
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
    assert_eq!(partial.spawn, ProjectScope::Deny);
}

/// The permissions of a saved record holding `saved`.
fn upgraded(mut saved: serde_json::Value) -> AgentPermissions {
    AgentPermissions::upgrade_record(&mut saved);
    assert!(saved.get("workers").is_none());
    serde_json::from_value(saved["permissions"].clone()).unwrap()
}

#[test]
fn saved_settings_that_no_longer_exist_convert_without_widening() {
    use serde_json::json;
    let bare = upgraded(json!({}));
    assert_eq!(bare, AgentPermissions::unstated());
    let switches = upgraded(json!({"permissions": {"worktrees": true, "land": false}}));
    assert_eq!(switches.worktrees, ProjectScope::Project);
    assert_eq!(switches.land, ProjectScope::Deny);

    let boards = |own: bool| {
        upgraded(json!({"permissions": {
            "board_access": "write", "own_project_board": own, "visible_boards": ["other"]
        }}))
    };
    assert_eq!(boards(true).board_access, BoardAccess::Write);
    assert_eq!(boards(true).boards, BoardScope::Project);
    assert_eq!(boards(false).board_access, BoardAccess::Off);

    for (workers, spawn) in [
        (json!({"enabled": false}), ProjectScope::Deny),
        (json!({"enabled": true}), ProjectScope::Project),
        (
            json!({"enabled": true, "all_templates": false, "templates": ["review"]}),
            ProjectScope::Project,
        ),
        (
            json!({"enabled": true, "all_templates": false, "templates": []}),
            ProjectScope::Deny,
        ),
    ] {
        let saved = upgraded(json!({"workers": workers, "permissions": {}}));
        assert_eq!(saved.spawn, spawn, "{workers}");
    }

    // Current settings pass through, whatever was left beside them.
    let current = AgentPermissions {
        boards: BoardScope::All,
        spawn: ProjectScope::Deny,
        ..Default::default()
    };
    let mut record = json!({"permissions": current, "workers": {"enabled": true}});
    record["permissions"]["own_project_board"] = false.into();
    assert_eq!(upgraded(record), current);
}

#[test]
fn landing_takes_the_narrower_of_its_two_permissions() {
    let permissions = AgentPermissions {
        worktrees: ProjectScope::All,
        ..Default::default()
    };
    assert_eq!(permissions.landing(), ProjectScope::Project);
}

#[test]
fn all_is_the_widest_scope_and_a_ceiling_narrows_it() {
    let all = AgentPermissions {
        delete: PermissionScope::AllAgents,
        flows: ProjectScope::All,
        ..Default::default()
    };
    let worker = all.clone().intersect(&AgentPermissions::default());
    assert_eq!(worker.delete, PermissionScope::ProjectAgents);
    assert_eq!(worker.flows, ProjectScope::Project);
    assert_eq!(
        all.clone().intersect(&all).delete,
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
fn boards_reach_the_project_or_all_and_a_ceiling_narrows_them() {
    let own = AgentPermissions::default();
    let all = AgentPermissions {
        boards: BoardScope::All,
        ..Default::default()
    };
    assert!(all.sees_board("two", Some("one")) && all.sees_board("two", None));
    assert_eq!(all.seen_boards(Some("one")), None, "every board");
    assert_eq!(own.seen_boards(Some("one")), Some(vec!["one".to_owned()]));
    assert_eq!(own.seen_boards(None), Some(Vec::new()));
    for (child, ceiling) in [(&all, &own), (&own, &all)] {
        assert_eq!(child.clone().intersect(ceiling).boards, BoardScope::Project);
    }
    assert_eq!(all.clone().intersect(&all).boards, BoardScope::All);
}

#[test]
fn spawned_workers_never_inherit_land() {
    let granted = AgentPermissions {
        land: ProjectScope::All,
        worktrees: ProjectScope::All,
        ..AgentPermissions::default()
    };
    let worker = granted.clone().intersect(&granted);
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
        template.clone().intersect(parent).flows
    };
    assert_eq!(inherits(&allowed, &allowed), ProjectScope::Project);
    assert_eq!(inherits(&allowed, &denied), ProjectScope::Deny);
    assert_eq!(inherits(&denied, &allowed), ProjectScope::Deny);
    let parsed: AgentPermissions = serde_json::from_str(r#"{"flows":"project"}"#).unwrap();
    assert_eq!(parsed.flows, ProjectScope::Project);
}
