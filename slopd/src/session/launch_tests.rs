use super::*;
use crate::config::LibraryItemKind;
use serde_json::json;

#[test]
fn launch_requests_keep_flat_wire_fields() {
    let request: RunWhere = serde_json::from_value(json!({
        "worktree": "checkout", "project": "repo", "temp": true,
        "cols": 90, "rows": 30,
    }))
    .unwrap();
    assert_eq!(request.worktree, "checkout");
    assert_eq!(request.project.as_deref(), Some("repo"));
    assert!(request.temp);
    assert_eq!((request.cols, request.rows), (Some(90), Some(30)));
}

/// Permit only prompt and shell library items as agent errands.
/// Reject definitions that cannot launch agent errands.
#[test]
fn only_runnable_library_pass_the_errand_guard() {
    let sc = |kind| LaunchContent {
        name: "x".into(),
        kind,
        ..Default::default()
    };
    sc(LibraryItemKind::Prompt).validate().unwrap();
    sc(LibraryItemKind::Shell).validate().unwrap();
    assert!(sc(LibraryItemKind::FileAction).validate().is_err());
}
