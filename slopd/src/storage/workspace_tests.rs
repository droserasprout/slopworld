use super::*;
use crate::{config::ProjectCfg, worktrees::Worktree};

#[test]
fn projects_preserve_order_extensions_and_clear_known_fields() {
    let mut store = Store::<ProjectCfg>::empty();
    let project = ProjectCfg {
        id: "1111111111111111".into(),
        name: "repo".into(),
        dir: "/tmp".into(),
        worktree_root: "/tmp/trees".into(),
        ..Default::default()
    };
    let plan = store.prepare(std::slice::from_ref(&project)).unwrap();
    store.publish(plan);
    store
        .entries
        .get_mut(&project.id)
        .unwrap()
        .raw
        .as_table_mut()
        .unwrap()
        .insert("future".into(), "retained".into());
    let mut edited = project.clone();
    edited.name = "renamed".into();
    edited.worktree_root.clear();
    let plan = store.prepare(&[edited]).unwrap();
    let Mutation::Replace(text) = &plan.changes[0].mutation else {
        panic!("expected replacement")
    };
    let raw: toml::Value = toml::from_str(text).unwrap();
    assert_eq!(raw["future"].as_str(), Some("retained"));
    assert!(raw.get("worktree_root").is_none());
    assert_eq!(raw["storage_order"].as_integer(), Some(0));
    store.publish(plan);
    let plan = store.prepare(&[]).unwrap();
    store.publish(plan);
    let plan = store.prepare(&[project]).unwrap();
    assert!(matches!(plan.changes[0].mutation, Mutation::Create(_)));
}

#[test]
fn worktree_validation_rejects_synthetic_main_and_duplicate_checkout_paths() {
    let store = Store::<Worktree>::empty();
    let mut row = Worktree {
        id: "main".into(),
        project_id: "1111111111111111".into(),
        name: "tree".into(),
        path: "/tmp/tree".into(),
        repository: "/tmp/repo/.git".into(),
        phase: crate::worktrees::WorktreePhase::Ready,
        ..Default::default()
    };
    assert!(store.prepare(std::slice::from_ref(&row)).is_err());
    row.id = crate::storage_id::draft_identity();
    store.prepare(std::slice::from_ref(&row)).unwrap();
    let mut other = row.clone();
    other.id = "2222222222222222".into();
    assert!(store.prepare(&[row, other]).is_err());
}

#[test]
fn worktree_phases_keep_saved_names_and_reject_unknown_values() {
    use crate::worktrees::WorktreePhase;
    let mut row = Worktree {
        id: "1111111111111111".into(),
        project_id: "2222222222222222".into(),
        name: "tree".into(),
        path: "/tmp/tree".into(),
        repository: "/tmp/repo/.git".into(),
        ..Default::default()
    };
    for (phase, name) in [
        (WorktreePhase::Allocating, "allocating"),
        (WorktreePhase::Ready, "ready"),
        (WorktreePhase::Removing, "removing"),
        (WorktreePhase::Relocating, "relocating"),
        (WorktreePhase::Error, "error"),
    ] {
        row.phase = phase;
        let mut raw = row.document(0, None).unwrap();
        assert_eq!(raw["phase"].as_str(), Some(name));
        assert!(raw.get("relocation").is_none());
        let loaded = Worktree::decode(&raw).unwrap();
        assert_eq!(loaded.phase, phase);
        assert!(loaded.relocation.is_none());
        raw["phase"] = "unknown".into();
        Worktree::decode(&raw).unwrap_err();
    }
}

#[test]
fn a_worktree_landing_receipt_is_replaced_and_reloads_with_its_new_tip() {
    use crate::worktrees::{LandedTip, WorktreePhase};
    let mut tree = Worktree {
        id: "1111111111111111".into(),
        project_id: "2222222222222222".into(),
        name: "feature".into(),
        path: "/tmp/feature".into(),
        repository: "/tmp/repo/.git".into(),
        phase: WorktreePhase::Ready,
        ..Default::default()
    };
    let old = tree.document(0, None).unwrap();
    assert!(Worktree::decode(&old).unwrap().landed.is_none());
    tree.landed = Some(LandedTip {
        target: "refs/heads/main".into(),
        tip: "first".into(),
    });
    let first = tree.document(0, Some(&old)).unwrap();
    assert_eq!(Worktree::decode(&first).unwrap().landed, tree.landed);
    tree.landed.as_mut().unwrap().tip = "second".into();
    let second = tree.document(0, Some(&first)).unwrap();
    assert_eq!(Worktree::decode(&second).unwrap().landed, tree.landed);
}

#[test]
fn relocation_evidence_preserves_extensions_and_retires_with_the_intent() {
    use crate::worktrees::{RelocationIntent, WorktreePhase};
    let mut row = Worktree {
        id: "1111111111111111".into(),
        project_id: "2222222222222222".into(),
        name: "tree".into(),
        path: "/tmp/tree".into(),
        repository: "/tmp/repo/.git".into(),
        phase: WorktreePhase::Relocating,
        error: "Existing prose-only recovery evidence".into(),
        ..Default::default()
    };
    assert!(row.validate().is_err());

    row.relocation = Some(RelocationIntent {
        source: row.path.clone(),
        destination: "/tmp/moved".into(),
    });
    row.validate().unwrap();
    let mut raw = row.document(0, None).unwrap();
    raw["relocation"]
        .as_table_mut()
        .unwrap()
        .insert("future".into(), "retained".into());
    let mut loaded = Worktree::decode(&raw).unwrap();
    assert_eq!(loaded.relocation, row.relocation);
    loaded.relocation.as_mut().unwrap().destination = "/tmp/changed".into();
    let edited = loaded.document(0, Some(&raw)).unwrap();
    assert_eq!(edited["relocation"]["future"].as_str(), Some("retained"));
    assert_eq!(
        edited["relocation"]["destination"].as_str(),
        Some("/tmp/changed")
    );

    loaded.phase = WorktreePhase::Ready;
    assert!(loaded.validate().is_err());
    loaded.relocation = None;
    loaded.validate().unwrap();
    assert!(
        loaded
            .document(0, Some(&edited))
            .unwrap()
            .get("relocation")
            .is_none()
    );
}

#[tokio::test]
async fn discovery_preserves_array_order_and_rejects_bad_identity_order_and_aliases() {
    let root =
        std::env::temp_dir().join(format!("slopd-workspace-records-{}", uuid::Uuid::new_v4()));
    let binding = StorageBinding::new(
        &root.join("config"),
        &root.join("data"),
        &root.join("config/settings.toml"),
    )
    .unwrap();
    let mut values = vec![
        ProjectCfg::at("first", "/tmp").with_id("ffffffffffffffff"),
        ProjectCfg::at("second", "/tmp").with_id("1111111111111111"),
    ];
    let plan = Store::<ProjectCfg>::empty().prepare(&values).unwrap();
    let gate = std::sync::Arc::new(tokio::sync::Mutex::new(()))
        .lock_owned()
        .await;
    super::super::transaction::commit_in_operation(&binding, plan.changes, &gate)
        .await
        .unwrap();
    let loaded = Store::<ProjectCfg>::load(&binding).await.unwrap();
    assert_eq!(
        loaded
            .ordered()
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>(),
        ["first", "second"]
    );
    values.reverse();
    assert!(loaded.prepare(&values).is_err());
    let first = project_target("ffffffffffffffff")
        .resolve(&binding)
        .unwrap();
    let original = std::fs::read_to_string(&first).unwrap();
    std::fs::write(
        &first,
        original.replace("storage_order = 0", "storage_order = 1"),
    )
    .unwrap();
    Store::<ProjectCfg>::load(&binding).await.unwrap_err();
    std::fs::write(
        &first,
        original.replace("ffffffffffffffff", "2222222222222222"),
    )
    .unwrap();
    Store::<ProjectCfg>::load(&binding).await.unwrap_err();
    std::fs::remove_file(&first).unwrap();
    let outside = root.join("outside.toml");
    std::fs::write(&outside, original).unwrap();
    std::os::unix::fs::symlink(&outside, &first).unwrap();
    Store::<ProjectCfg>::load(&binding).await.unwrap_err();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn project_mount_extensions_follow_destination_and_disappear_with_removed_mounts() {
    let raw: toml::Value = toml::from_str(
        r#"
id = "1111111111111111"
name = "repo"
dir = "/tmp/repo"
storage_order = 0
future = "root"
[[mounts]]
from = "/tmp/shared"
to = "shared"
mode = "rw"
future = "mount"
"#,
    )
    .unwrap();
    let mut project = ProjectCfg::decode(&raw).unwrap();
    project.mounts[0].from = "/tmp/changed".into();
    let edited = project.document(0, Some(&raw)).unwrap();
    assert_eq!(edited["mounts"][0]["future"].as_str(), Some("mount"));
    assert_eq!(edited["mounts"][0]["from"].as_str(), Some("/tmp/changed"));
    project.mounts.clear();
    let cleared = project.document(0, Some(&raw)).unwrap();
    assert!(cleared["mounts"].as_array().unwrap().is_empty());
    assert_eq!(cleared["future"].as_str(), Some("root"));
}
