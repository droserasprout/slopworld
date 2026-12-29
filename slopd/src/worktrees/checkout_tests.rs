use super::*;

#[tokio::test]
async fn managed_destination_rejects_symlink_parents_and_protected_paths() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    let project = root.join("project");
    std::fs::create_dir(&project).unwrap();
    let alias = root.join("alias");
    std::os::unix::fs::symlink(&project, &alias).unwrap();
    assert_eq!(
        checked_worktree_destination(&alias, "tree")
            .await
            .unwrap_err()
            .to_string(),
        "worktree project directory cannot be a symlink"
    );
    let accepted = checked_worktree_destination(&project, "tree")
        .await
        .unwrap();
    assert_eq!(accepted, project.canonicalize().unwrap().join("tree"));
    assert!(!accepted.exists(), "validation must not create directories");
    std::fs::create_dir_all(root.join("data")).unwrap();
    assert!(
        checked_worktree_destination(&root.join("data"), "sessions")
            .await
            .unwrap_err()
            .to_string()
            .contains("worktree reaches session private state")
    );
}

mod teardown {
    use super::*;
    use crate::application::worktrees::{WorktreeRequest, Worktrees};
    use crate::config::{Config, ProjectCfg};
    use crate::worktrees::{WorktreePhase, allocate};

    struct Teardown {
        root: PathBuf,
        manager: std::sync::Arc<crate::session::SessionRuntime>,
    }

    impl Teardown {
        fn new() -> Self {
            let root = crate::worktrees::tests::repo();
            let manager = crate::session::test_manager(Config {
                projects: vec![ProjectCfg {
                    name: "repo".into(),
                    dir: root.to_string_lossy().into_owned(),
                    worktree_root: root.join("trees").to_string_lossy().into_owned(),
                    ..Default::default()
                }],
                ..Default::default()
            });
            Self { root, manager }
        }

        fn worktrees(&self) -> Worktrees {
            Worktrees::new(&crate::application::Application::from_runtime(
                &self.manager,
            ))
        }

        async fn managed(&self, name: &str) -> Worktree {
            Box::pin(self.worktrees().create_worktree(WorktreeRequest {
                project: "repo".into(),
                name: name.into(),
                ..Default::default()
            }))
            .await
            .unwrap()
        }

        /// A linked checkout Git created outside the daemon, registered under `name`.
        async fn external(&self, directory: &str, branch: &str, name: &str) -> Worktree {
            let path = self.root.join(directory);
            std::fs::create_dir(&path).unwrap();
            let base = git(&self.root, &["rev-parse", "HEAD"]).await.unwrap();
            allocate(&self.root, &path, branch, &base).await.unwrap();
            Box::pin(self.worktrees().create_worktree(WorktreeRequest {
                project: "repo".into(),
                name: name.into(),
                path: path.to_string_lossy().into_owned(),
                ..Default::default()
            }))
            .await
            .unwrap()
        }

        async fn remove(&self, selector: &str, options: RemovalOptions) -> Result<()> {
            self.worktrees()
                .remove_selected_worktree(
                    "repo".into(),
                    selector.into(),
                    options,
                    crate::flows::events::Actor::Host,
                    crate::application::worktrees::always(),
                )
                .await
        }

        fn host_git(&self, directory: &Path, args: &[&str]) {
            assert!(
                crate::test_support::git()
                    .arg("-C")
                    .arg(directory)
                    .args([
                        "-c",
                        "user.name=Test",
                        "-c",
                        "user.email=test@example.invalid"
                    ])
                    .args(args)
                    .status()
                    .unwrap()
                    .success(),
                "git {args:?}"
            );
        }

        async fn branch_exists(&self, branch: &str) -> bool {
            git(
                &self.root,
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("refs/heads/{branch}"),
                ],
            )
            .await
            .is_ok()
        }

        async fn registered(&self, worktree: &Worktree) -> bool {
            git(&self.root, &["worktree", "list", "--porcelain"])
                .await
                .unwrap()
                .lines()
                .any(|line| line == format!("worktree {}", worktree.path))
        }

        fn record(&self, id: &str) -> Option<Worktree> {
            self.manager
                .worktree_records()
                .worktrees
                .into_iter()
                .find(|w| w.id == id)
        }
    }

    impl Drop for Teardown {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.root));
        }
    }

    const BRANCH: RemovalOptions = RemovalOptions {
        delete_files: false,
        delete_branch: true,
        force: false,
    };

    #[tokio::test]
    async fn removal_by_name_deletes_a_merged_branch_and_keeps_an_unmerged_one_unless_forced() {
        let fixture = Teardown::new();
        let merged = fixture.managed("merged").await;
        fixture.remove("merged", BRANCH).await.unwrap();
        assert!(!Path::new(&merged.path).exists());
        assert!(!fixture.branch_exists("merged").await);
        assert!(fixture.record(&merged.id).is_none());

        // Refusal precedes every deletion: checkout, branch and a ready record all remain.
        let work = fixture.managed("work").await;
        let checkout = Path::new(&work.path);
        fixture.host_git(
            checkout,
            &["commit", "--quiet", "--allow-empty", "-m", "work"],
        );
        let error = fixture.remove("work", BRANCH).await.unwrap_err();
        assert!(
            error.to_string().contains("No other local branch"),
            "{error:#}"
        );
        assert!(checkout.join("file").exists());
        assert!(fixture.branch_exists("work").await);
        assert_eq!(
            fixture.record(&work.id).unwrap().phase,
            WorktreePhase::Ready
        );

        fixture
            .remove(
                "work",
                RemovalOptions {
                    force: true,
                    ..BRANCH
                },
            )
            .await
            .unwrap();
        assert!(!checkout.exists());
        assert!(!fixture.branch_exists("work").await);
        assert!(!fixture.registered(&work).await);
        assert!(fixture.record(&work.id).is_none());
    }

    #[tokio::test]
    async fn forced_removal_discards_local_files_and_a_lock_but_keeps_the_branch() {
        let fixture = Teardown::new();
        let tree = fixture.managed("dirty").await;
        let checkout = Path::new(&tree.path);
        std::fs::write(checkout.join("untracked"), "discard me").unwrap();
        fixture.host_git(&fixture.root, &["worktree", "lock", &tree.path]);

        fixture
            .remove(&tree.id, RemovalOptions::default())
            .await
            .unwrap_err();
        std::fs::remove_file(checkout.join("untracked")).unwrap();
        let error = fixture
            .remove(&tree.id, RemovalOptions::default())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("locked"), "{error:#}");
        std::fs::write(checkout.join("untracked"), "discard me").unwrap();

        fixture
            .remove(
                &tree.id,
                RemovalOptions {
                    force: true,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(!checkout.exists());
        assert!(!fixture.registered(&tree).await);
        assert!(fixture.branch_exists("dirty").await);
    }

    #[tokio::test]
    async fn external_checkout_files_and_branch_go_only_when_both_are_requested() {
        let fixture = Teardown::new();
        let tree = fixture.external("outside", "agent-branch", "agent").await;
        let checkout = Path::new(&tree.path);

        // Its branch stays checked out while the files stay, so nothing is unregistered.
        fixture.remove("agent", BRANCH).await.unwrap_err();
        assert!(fixture.record(&tree.id).is_some());

        std::fs::write(checkout.join("untracked"), "keep me").unwrap();
        let files = RemovalOptions {
            delete_files: true,
            ..BRANCH
        };
        fixture.remove("agent", files).await.unwrap_err();
        assert!(checkout.join("untracked").exists());
        assert!(fixture.branch_exists("agent-branch").await);
        std::fs::remove_file(checkout.join("untracked")).unwrap();

        fixture.remove("agent", files).await.unwrap();
        assert!(!checkout.exists());
        assert!(!fixture.registered(&tree).await);
        assert!(!fixture.branch_exists("agent-branch").await);
        assert!(fixture.record(&tree.id).is_none());

        // The default still only unregisters, and repeated cleanup reports the missing record.
        let kept = fixture.external("kept", "kept-branch", "kept").await;
        fixture
            .remove("kept", RemovalOptions::default())
            .await
            .unwrap();
        assert!(Path::new(&kept.path).join("file").exists());
        assert!(fixture.registered(&kept).await);
        fixture
            .remove("kept", RemovalOptions::default())
            .await
            .unwrap_err();
    }

    #[tokio::test]
    async fn a_detached_checkout_has_no_branch_to_delete_and_stays_intact() {
        let fixture = Teardown::new();
        let tree = fixture.managed("detached").await;
        let checkout = Path::new(&tree.path);
        fixture.host_git(checkout, &["checkout", "--quiet", "--detach"]);
        let error = fixture.remove("detached", BRANCH).await.unwrap_err();
        assert!(
            error.to_string().contains("no branch to delete"),
            "{error:#}"
        );
        assert!(checkout.join("file").exists());
        fixture
            .remove("detached", RemovalOptions::default())
            .await
            .unwrap();
        assert!(fixture.branch_exists("detached").await);
    }

    /// Removals run with no gate, so both pass the early retention check on each other's
    /// branch. The recheck before deletion must leave the shared tip on one branch.
    #[tokio::test]
    async fn concurrent_branch_deletions_keep_a_shared_unmerged_tip_on_one_branch() {
        let fixture = Teardown::new();
        let first = fixture.managed("first").await;
        let second = fixture.managed("second").await;
        fixture.host_git(
            Path::new(&first.path),
            &["commit", "--quiet", "--allow-empty", "-m", "shared"],
        );
        fixture.host_git(
            Path::new(&second.path),
            &["merge", "--quiet", "--ff-only", "first"],
        );

        // Hold branch deletion until both checkouts are gone: each passed its early check.
        let deletion = fixture
            .manager
            .workspace
            .worktrees
            .branch_deletion
            .lock()
            .await;
        let release = async {
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
            while Path::new(&first.path).exists() || Path::new(&second.path).exists() {
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "both removals should delete their checkouts before branch deletion"
                );
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            drop(deletion);
        };
        let (first_result, second_result, ()) = tokio::join!(
            fixture.remove("first", BRANCH),
            fixture.remove("second", BRANCH),
            release
        );

        let refused = match (first_result, second_result) {
            (Ok(()), Err(error)) | (Err(error), Ok(())) => error,
            other => panic!("exactly one branch deletion must be refused: {other:?}"),
        };
        assert!(
            format!("{refused:#}").contains("branch was not deleted"),
            "{refused:#}"
        );
        let kept = [
            fixture.branch_exists("first").await,
            fixture.branch_exists("second").await,
        ];
        assert_eq!(kept.iter().filter(|kept| **kept).count(), 1, "{kept:?}");
    }

    #[tokio::test]
    async fn a_missing_checkout_still_gives_up_its_registration_and_branch() {
        let fixture = Teardown::new();
        let tree = fixture.managed("vanished").await;
        std::fs::remove_dir_all(&tree.path).unwrap();
        fixture.remove("vanished", BRANCH).await.unwrap();
        assert!(!fixture.registered(&tree).await);
        assert!(!fixture.branch_exists("vanished").await);
        assert!(fixture.record(&tree.id).is_none());
    }
}
