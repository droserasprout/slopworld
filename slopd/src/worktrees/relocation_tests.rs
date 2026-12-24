use super::*;
use crate::application::{Application, worktrees::Worktrees};
use crate::config::{Config, ProjectCfg};
use crate::storage::workspace;

#[tokio::test]
async fn partial_batch_failure_restores_earlier_moves_and_retains_recovery_intent() {
    partial_batch_failure(false, false).await;
}

#[tokio::test]
async fn partial_batch_and_reverse_failure_preserve_checkouts_until_repeated_recovery() {
    partial_batch_failure(true, false).await;
}

#[tokio::test]
async fn restart_after_a_partial_batch_failure_settles_the_restored_tree_and_keeps_the_ambiguous_one()
 {
    partial_batch_failure(false, true).await;
}

#[tokio::test]
async fn restart_after_a_partial_batch_and_reverse_failure_keeps_both_ambiguous_trees() {
    partial_batch_failure(true, true).await;
}

/// `restart` drops the plan, as a daemon stop would, and runs startup recovery instead
/// of the plan's own rollback.
async fn partial_batch_failure(block_reverse: bool, restart: bool) {
    let root = super::super::tests::repo();
    let manager = crate::session::test_manager(Config {
        projects: vec![
            ProjectCfg::at("repo", root.to_string_lossy().into_owned()).with_id("1111111111111111"),
        ],
        ..Default::default()
    });
    let app = Application::from_runtime(&manager);
    let configuration = &app.workspace.configuration;
    let (original, moves) = checkouts(&root).await;
    manager.save_worktrees(&original).await.unwrap();
    let mut plan = Relocations::new(original, moves).unwrap();
    // Run synchronously after A's Git repair, before B's move: no timing-dependent sabotage.
    plan.after_first_move = Some(Box::new({
        let root = root.clone();
        move || {
            assert!(!root.join("first").exists());
            assert!(root.join("moved-first/uncommitted").exists());
            std::fs::create_dir(root.join("moved-second")).unwrap();
            std::fs::write(root.join("moved-second/sentinel"), "untouched").unwrap();
            if block_reverse {
                std::fs::create_dir(root.join("first")).unwrap();
                std::fs::write(root.join("first/sentinel"), "untouched").unwrap();
            }
        }
    }));
    let error = plan
        .execute_pending(configuration)
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("moved-second"), "{error}");
    assert_eq!(error.contains("rollback also failed"), block_reverse);
    let first = if block_reverse {
        "moved-first"
    } else {
        "first"
    };
    assert_registration(&root, first).await;
    let binding = &manager.workspace.configuration.records.binding;
    let pending = workspace::Store::<Worktree>::load(binding)
        .await
        .unwrap()
        .ordered();
    assert_eq!(pending.len(), 2);
    for tree in &pending {
        assert_eq!(tree.phase, WorktreePhase::Relocating);
        let intent = tree.relocation.as_ref().unwrap();
        assert_eq!(intent.source, tree.path);
        assert_eq!(
            intent.destination,
            root.join(format!("moved-{}", tree.name)).to_string_lossy()
        );
    }
    if restart {
        // A daemon stop loses the plan; only startup recovery remains.
        drop(plan);
        assert_restart_recovery(&Worktrees::new(&app), &manager, &root, block_reverse, first).await;
        return;
    }
    if block_reverse {
        assert!(plan.rollback(configuration).await.is_err());
        assert_eq!(
            std::fs::read_to_string(root.join("first/sentinel")).unwrap(),
            "untouched"
        );
        std::fs::remove_file(root.join("first/sentinel")).unwrap();
        std::fs::remove_dir(root.join("first")).unwrap();
    }
    for _ in 0..2 {
        plan.rollback(configuration).await.unwrap();
        let restored = workspace::Store::<Worktree>::load(binding)
            .await
            .unwrap()
            .ordered();
        for tree in restored {
            assert_eq!(tree.phase, WorktreePhase::Ready);
            assert!(tree.relocation.is_none());
            assert_eq!(tree.path, root.join(&tree.name).to_string_lossy());
            assert_eq!(
                std::fs::read_to_string(Path::new(&tree.path).join("uncommitted")).unwrap(),
                tree.name
            );
        }
        assert!(!root.join("moved-first").exists());
        assert_registration(&root, "first").await;
    }
    std::fs::remove_dir_all(root).unwrap();
}

async fn assert_restart_recovery(
    owner: &Worktrees,
    manager: &crate::session::SessionRuntime,
    root: &Path,
    block_reverse: bool,
    first: &str,
) {
    let records = recover_twice(owner, manager).await;
    for tree in &records {
        // Only `first` without a blocked reverse move has a single tree left: the
        // restored source. `moved-second` and the recreated `first` make the rest ambiguous.
        if tree.name == "first" && !block_reverse {
            assert_settled(tree, root, "first");
        } else {
            assert_eq!(tree.phase, WorktreePhase::Relocating);
            assert!(tree.relocation.is_some());
        }
    }
    assert_eq!(
        std::fs::read_to_string(root.join("moved-second/sentinel")).unwrap(),
        "untouched"
    );
    if block_reverse {
        assert_eq!(
            std::fs::read_to_string(root.join("first/sentinel")).unwrap(),
            "untouched"
        );
    }
    assert_registration(root, first).await;
    std::fs::remove_dir_all(root).unwrap();
}

async fn checkouts(root: &Path) -> (Store, Vec<(usize, Worktree)>) {
    let mut original = Store::default();
    let mut moves = Vec::new();
    for (index, name) in ["first", "second"].into_iter().enumerate() {
        let path = root.join(name);
        std::fs::create_dir(&path).unwrap();
        crate::worktrees::allocate(root, &path, name, "HEAD")
            .await
            .unwrap();
        std::fs::write(path.join("uncommitted"), name).unwrap();
        let tree = Worktree {
            id: format!("{index:016x}"),
            project_id: "1111111111111111".into(),
            name: name.into(),
            path: path.to_string_lossy().into_owned(),
            repository: root.join(".git").to_string_lossy().into_owned(),
            managed: true,
            phase: WorktreePhase::Ready,
            ..Default::default()
        };
        let mut moved = tree.clone();
        moved.path = root
            .join(format!("moved-{name}"))
            .to_string_lossy()
            .into_owned();
        moves.push((index, moved));
        original.worktrees.push(tree);
    }
    (original, moves)
}

async fn assert_registration(root: &Path, first: &str) {
    for name in [first, "second"] {
        assert!(root.join(name).join("uncommitted").exists());
        let registration =
            crate::worktrees::git(&root.join(name), &["rev-parse", "--show-toplevel"])
                .await
                .unwrap();
        assert_eq!(registration, root.join(name).to_string_lossy());
    }
    let registered = crate::worktrees::git(root, &["worktree", "list", "--porcelain"])
        .await
        .unwrap();
    assert!(registered.contains(&format!("worktree {}\n", root.join(first).display())));
    assert!(registered.contains(&format!("worktree {}\n", root.join("second").display())));
}

#[tokio::test]
async fn repair_failure_after_move_restores_files_and_registration_but_retains_intent() {
    failed_repair(super::super::RepairFailure::AfterMove).await;
}

#[tokio::test]
async fn repair_failure_cannot_overwrite_a_recreated_source_directory() {
    failed_repair(super::super::RepairFailure::RestoreDirectory).await;
}

#[tokio::test]
async fn failed_original_registration_repair_preserves_files_and_recovery_intent() {
    failed_repair(super::super::RepairFailure::RestoreRegistration).await;
}

async fn failed_repair(failure: super::super::RepairFailure) {
    use super::super::RepairFailure;
    let root = super::super::tests::repo();
    let manager = crate::session::test_manager(Config::default());
    let app = Application::from_runtime(&manager);
    let configuration = &app.workspace.configuration;
    let (original, moves) = checkouts(&root).await;
    manager.save_worktrees(&original).await.unwrap();
    let mut plan = Relocations::new(original, moves).unwrap();
    plan.repair_failure = Some(failure);
    let error = format!(
        "{:#}",
        plan.execute_pending(configuration).await.unwrap_err()
    );
    let expected = match failure {
        RepairFailure::AfterMove => "injected repair failure after move",
        RepairFailure::RestoreDirectory => "restoring checkout after failed Git repair",
        RepairFailure::RestoreRegistration => "repairing original Git worktree after failed move",
    };
    assert!(error.contains(expected), "{error}");
    let retained = if matches!(failure, RepairFailure::RestoreDirectory) {
        assert_eq!(
            std::fs::read_to_string(root.join("first/sentinel")).unwrap(),
            "do not overwrite"
        );
        "moved-first"
    } else {
        assert!(!root.join("moved-first").exists());
        "first"
    };
    assert_eq!(
        std::fs::read_to_string(root.join(retained).join("uncommitted")).unwrap(),
        "first"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("second/uncommitted")).unwrap(),
        "second"
    );
    let registration = std::fs::read_to_string(root.join(".git/worktrees/first/gitdir")).unwrap();
    let registered = if matches!(failure, RepairFailure::AfterMove) {
        "first"
    } else {
        "moved-first"
    };
    assert_eq!(
        registration.trim(),
        root.join(registered).join(".git").to_str().unwrap()
    );
    if !matches!(failure, RepairFailure::RestoreRegistration) {
        assert_registration(&root, retained).await;
    }
    // Recovery settles a record only where exactly one tree exists; it never guesses
    // between a recreated source and the moved checkout.
    let records = recover_twice(&Worktrees::new(&app), &manager).await;
    for tree in &records {
        if tree.name == "first" && matches!(failure, RepairFailure::RestoreDirectory) {
            assert_eq!(tree.phase, WorktreePhase::Relocating);
            let intent = tree.relocation.as_ref().unwrap();
            assert_eq!(intent.source, root.join("first").to_string_lossy());
            assert_eq!(
                intent.destination,
                root.join("moved-first").to_string_lossy()
            );
        } else {
            assert_settled(tree, &root, &tree.name);
        }
    }
    if matches!(failure, RepairFailure::RestoreDirectory) {
        assert_eq!(
            std::fs::read_to_string(root.join("first/sentinel")).unwrap(),
            "do not overwrite"
        );
    } else {
        // Recovery's repair also restores the registration a failed reverse repair left behind.
        let registration =
            std::fs::read_to_string(root.join(".git/worktrees/first/gitdir")).unwrap();
        assert_eq!(
            registration.trim(),
            root.join("first/.git").to_str().unwrap()
        );
    }
    assert_registration(&root, retained).await;
    std::fs::remove_dir_all(root).unwrap();
}

/// Run startup recovery twice (it must be idempotent) and return the persisted records.
async fn recover_twice(
    owner: &Worktrees,
    manager: &crate::session::SessionRuntime,
) -> Vec<Worktree> {
    let binding = &manager.workspace.configuration.records.binding;
    owner.recover_worktrees().await.unwrap();
    let first = workspace::Store::<Worktree>::load(binding)
        .await
        .unwrap()
        .ordered();
    owner.recover_worktrees().await.unwrap();
    let second = workspace::Store::<Worktree>::load(binding)
        .await
        .unwrap()
        .ordered();
    let summary = |records: &[Worktree]| {
        records
            .iter()
            .map(|tree| {
                (
                    tree.phase,
                    tree.path.clone(),
                    tree.relocation.is_some(),
                    tree.error.clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(summary(&first), summary(&second));
    second
}

fn assert_settled(tree: &Worktree, root: &Path, name: &str) {
    assert_eq!(tree.phase, WorktreePhase::Ready, "{}", tree.error);
    assert!(tree.relocation.is_none() && tree.error.is_empty());
    assert_eq!(tree.path, root.join(name).to_string_lossy());
    assert_eq!(
        std::fs::read_to_string(root.join(name).join("uncommitted")).unwrap(),
        tree.name
    );
}

#[tokio::test]
async fn cleanly_undone_failures_return_records_to_ready() {
    use super::super::RepairFailure;
    for (failure, stranded) in [
        (None, false),
        (Some(RepairFailure::AfterMove), false),
        (Some(RepairFailure::RestoreDirectory), true),
    ] {
        let root = super::super::tests::repo();
        let manager = crate::session::test_manager(Config::default());
        let app = Application::from_runtime(&manager);
        let configuration = &app.workspace.configuration;
        let (original, moves) = checkouts(&root).await;
        manager.save_worktrees(&original).await.unwrap();
        let mut plan = Relocations::new(original, moves).unwrap();
        if let Some(failure) = failure {
            plan.repair_failure = Some(failure);
        } else {
            plan.after_first_move = Some(Box::new({
                let root = root.clone();
                move || std::fs::create_dir(root.join("moved-second")).unwrap()
            }));
        }
        plan.execute_or_restore(configuration).await.unwrap_err();
        let records =
            workspace::Store::<Worktree>::load(&manager.workspace.configuration.records.binding)
                .await
                .unwrap()
                .ordered();
        for tree in records {
            if stranded {
                assert_eq!(tree.phase, WorktreePhase::Relocating);
            } else {
                assert_eq!(tree.phase, WorktreePhase::Ready);
                assert!(tree.relocation.is_none() && tree.error.is_empty());
                assert_eq!(tree.path, root.join(&tree.name).to_string_lossy());
            }
        }
        if !stranded {
            assert_registration(&root, "first").await;
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
