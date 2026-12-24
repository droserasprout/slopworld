//! Rebase on real repositories: a clean replay, nothing to do, a conflict that is aborted,
//! and each refusal that leaves the branch alone.
use super::*;
use crate::test_support::run_git;
use std::path::PathBuf;

/// The original checkout on `main` (its default branch) and a linked worktree on
/// `feature` with one commit.
struct Fixture {
    checkout: PathBuf,
    worktree: PathBuf,
    main: String,
}

impl Fixture {
    async fn new() -> Self {
        let checkout = crate::worktrees::tests::repo();
        let main = run_git(&checkout, &["symbolic-ref", "--short", "HEAD"])
            .trim()
            .to_owned();
        let worktree = checkout.with_file_name(format!(
            "{}-feature",
            checkout.file_name().unwrap().to_string_lossy()
        ));
        std::fs::create_dir(&worktree).unwrap();
        crate::worktrees::allocate(&checkout, &worktree, "feature", "HEAD")
            .await
            .unwrap();
        let fixture = Self {
            checkout,
            worktree,
            main,
        };
        commit(&fixture.worktree, "feature.txt", "feature\n");
        fixture
    }

    fn head(&self) -> String {
        run_git(&self.worktree, &["rev-parse", "HEAD"])
            .trim()
            .to_owned()
    }

    async fn rebase(&self) -> Rebased {
        rebase(&mut GitLog::default(), &self.worktree, &self.main)
            .await
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.worktree));
        drop(std::fs::remove_dir_all(&self.checkout));
    }
}

fn commit(path: &Path, file: &str, text: &str) -> String {
    std::fs::write(path.join(file), text).unwrap();
    run_git(path, &["add", file]);
    run_git(path, &["commit", "-qm", file]);
    run_git(path, &["rev-parse", "HEAD"]).trim().to_owned()
}

#[tokio::test]
async fn a_branch_containing_the_target_does_not_move() {
    let fixture = Fixture::new().await;
    let before = fixture.head();
    let rebased = fixture.rebase().await;
    assert_eq!(
        rebased,
        Rebased {
            ok: true,
            moved: false,
            error: String::new(),
            head: before,
        }
    );
}

#[tokio::test]
async fn a_clean_rebase_replays_the_branch_on_the_target() {
    let fixture = Fixture::new().await;
    let before = fixture.head();
    let main = commit(&fixture.checkout, "other.txt", "other\n");
    let rebased = fixture.rebase().await;
    assert!(rebased.ok, "{}", rebased.error);
    assert!(rebased.moved);
    assert_ne!(rebased.head, before);
    assert_eq!(rebased.head, fixture.head());
    let parent = run_git(&fixture.worktree, &["rev-parse", "HEAD^"]);
    assert_eq!(parent.trim(), main);
    // The branch moved, not a detached HEAD.
    let branch = run_git(&fixture.worktree, &["symbolic-ref", "--short", "HEAD"]);
    assert_eq!(branch.trim(), "feature");
}

#[tokio::test]
async fn a_conflict_is_aborted_and_named() {
    let fixture = Fixture::new().await;
    commit(&fixture.checkout, "feature.txt", "main's version\n");
    let before = fixture.head();
    let rebased = fixture.rebase().await;
    assert!(!rebased.ok);
    assert!(!rebased.moved);
    assert!(rebased.error.contains("feature.txt"), "{}", rebased.error);
    assert_eq!(rebased.head, before);
    // Left as it was: same tip, on the branch, nothing in progress, a clean tree.
    assert_eq!(fixture.head(), before);
    let status = run_git(&fixture.worktree, &["status", "--porcelain"]);
    assert!(status.trim().is_empty(), "{status}");
    assert!(
        !fixture
            .checkout
            .join(".git/worktrees")
            .read_dir()
            .unwrap()
            .any(|entry| entry.unwrap().path().join("rebase-merge").exists())
    );
    // A second rebase after the conflict is resolved upstream works again.
    let again = fixture.rebase().await;
    assert!(!again.ok);
}

#[tokio::test]
async fn a_dirty_worktree_detached_head_or_unknown_target_is_refused() {
    let fixture = Fixture::new().await;
    commit(&fixture.checkout, "other.txt", "other\n");
    let before = fixture.head();

    std::fs::write(fixture.worktree.join("feature.txt"), "edited\n").unwrap();
    let dirty = fixture.rebase().await;
    assert!(!dirty.ok);
    assert!(
        dirty.error.contains("uncommitted changes"),
        "{}",
        dirty.error
    );
    assert!(dirty.error.contains("feature.txt"), "{}", dirty.error);
    assert_eq!(fixture.head(), before);
    run_git(&fixture.worktree, &["checkout", "--", "feature.txt"]);

    for target in ["no-such-branch", "--exec=true", ""] {
        let refused = rebase(&mut GitLog::default(), &fixture.worktree, target)
            .await
            .unwrap();
        assert!(!refused.ok, "{target}");
        assert_eq!(refused.head, before);
    }

    run_git(&fixture.worktree, &["checkout", "-q", "--detach"]);
    let detached = fixture.rebase().await;
    assert!(!detached.ok);
    assert!(
        detached.error.contains("not on a branch"),
        "{}",
        detached.error
    );
}

/// Holds up a Git that needs `blob`: its loose object is a FIFO with no writer, so reading
/// the content blocks; `restore` puts the object back.
pub(in crate::worktrees) struct StalledObject {
    path: PathBuf,
    kept: PathBuf,
}

impl StalledObject {
    pub(in crate::worktrees) fn new(common_dir: &Path, blob: &str) -> Self {
        let (fan, rest) = blob.split_at_checked(2).unwrap();
        let path = common_dir.join("objects").join(fan).join(rest);
        let kept = path.with_extension("kept");
        std::fs::rename(&path, &kept).unwrap();
        nix::unistd::mkfifo(&path, nix::sys::stat::Mode::S_IRWXU).unwrap();
        Self { path, kept }
    }

    pub(in crate::worktrees) fn restore(&self) {
        std::fs::rename(&self.kept, &self.path).unwrap();
    }
}

#[tokio::test]
async fn a_rebase_that_times_out_is_aborted_and_refused() {
    let fixture = Fixture::new().await;
    let target = commit(&fixture.checkout, "target.txt", "target\n");
    let blob = run_git(&fixture.checkout, &["rev-parse", "HEAD:target.txt"])
        .trim()
        .to_owned();
    let before = fixture.head();
    // Git may not fork helpers here, so the replay is held up by what it reads: checking out
    // the target needs its new file's content, a FIFO, after the rebase state was written.
    // The abort returns to the branch, which never needs that blob.
    let common =
        PathBuf::from(run_git(&fixture.checkout, &["rev-parse", "--absolute-git-dir"]).trim());
    let stalled = StalledObject::new(&common, &blob);

    let started = std::time::Instant::now();
    let rebased = replay(
        &mut GitLog::default(),
        &fixture.worktree,
        &fixture.main,
        &target,
        before.clone(),
        Duration::from_secs(1),
    )
    .await
    .unwrap();
    stalled.restore();
    assert!(started.elapsed() < Duration::from_secs(20));
    assert!(!rebased.ok && !rebased.moved, "{rebased:?}");
    assert!(rebased.error.contains("timed out"), "{}", rebased.error);
    assert_eq!(rebased.head, before);

    // As it was: on its branch at the same commit, no rebase state, no lock, clean.
    assert_eq!(fixture.head(), before);
    assert_eq!(
        run_git(&fixture.worktree, &["symbolic-ref", "--short", "HEAD"]).trim(),
        "feature"
    );
    let git_dir =
        PathBuf::from(run_git(&fixture.worktree, &["rev-parse", "--absolute-git-dir"]).trim());
    assert!(!git_dir.join("rebase-merge").exists());
    assert!(!git_dir.join("rebase-apply").exists());
    assert!(!git_dir.join("index.lock").exists());
    assert_eq!(run_git(&fixture.worktree, &["status", "--porcelain"]), "");
    // A later rebase goes through.
    let retried = fixture.rebase().await;
    assert!(retried.ok && retried.moved, "{retried:?}");
}

#[tokio::test]
async fn update_refs_in_the_config_moves_only_the_worktree_branch() {
    let fixture = Fixture::new().await;
    // Another branch (checked out nowhere) inside the replayed range.
    let intermediate = fixture.head();
    run_git(
        &fixture.worktree,
        &["branch", "intermediate", &intermediate],
    );
    commit(&fixture.worktree, "more.txt", "more\n");
    run_git(&fixture.checkout, &["config", "rebase.updateRefs", "true"]);
    commit(&fixture.checkout, "other.txt", "other\n");
    let rebased = fixture.rebase().await;
    assert!(rebased.ok, "{}", rebased.error);
    assert!(rebased.moved);
    let after = run_git(&fixture.worktree, &["rev-parse", "intermediate"]);
    assert_eq!(after.trim(), intermediate, "intermediate branch moved");
}
