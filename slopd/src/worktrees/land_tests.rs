//! Land's Git effects on real repositories: the fast-forward, its rechecks, and what
//! it must never run.
use super::*;
use crate::test_support::run_git;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

type Pause = (PathBuf, Arc<Notify>, Arc<Notify>);
static PAUSES: Mutex<Vec<Pause>> = Mutex::new(Vec::new());

/// Stops `fast_forward` for `checkout` after its rechecks, before the merge.
pub(crate) async fn pause_before_merge(checkout: &Path) {
    let pause = {
        let mut pauses = PAUSES.lock().unwrap();
        pauses
            .iter()
            .position(|(path, _, _)| path == checkout)
            .map(|at| pauses.remove(at))
    };
    if let Some((_, reached, release)) = pause {
        reached.notify_one();
        release.notified().await;
    }
}

/// The original checkout, a linked worktree on branch `feature` with one commit, and the
/// repository's common directory.
struct Fixture {
    checkout: PathBuf,
    worktree: PathBuf,
    repository: PathBuf,
}

impl Fixture {
    async fn new() -> Self {
        let checkout = crate::worktrees::tests::repo();
        let worktree = checkout.with_file_name(format!(
            "{}-feature",
            checkout.file_name().unwrap().to_string_lossy()
        ));
        std::fs::create_dir(&worktree).unwrap();
        crate::worktrees::allocate(&checkout, &worktree, "feature", "HEAD")
            .await
            .unwrap();
        let fixture = Self {
            repository: checkout.join(".git"),
            checkout,
            worktree,
        };
        fixture.commit_in_worktree("feature.txt", "Add the feature");
        fixture
    }

    fn commit_in_worktree(&self, file: &str, subject: &str) -> String {
        std::fs::write(self.worktree.join(file), subject).unwrap();
        run_git(&self.worktree, &["add", file]);
        run_git(&self.worktree, &["commit", "-qm", subject]);
        self.head(&self.worktree)
    }

    fn head(&self, path: &Path) -> String {
        run_git(path, &["rev-parse", "HEAD"]).trim().to_owned()
    }

    async fn observe(&self) -> Observation {
        observe(
            &mut GitLog::default(),
            &self.checkout,
            &self.worktree,
            &self.repository,
        )
        .await
        .unwrap()
    }

    async fn land(&self, observation: &Observation) -> Result<()> {
        fast_forward(
            &mut GitLog::default(),
            &self.checkout,
            &self.worktree,
            observation.target.as_ref().unwrap(),
            &observation.tip,
        )
        .await
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.worktree));
        drop(std::fs::remove_dir_all(&self.checkout));
    }
}

#[tokio::test]
async fn a_clean_checkout_fast_forwards_to_the_worktree_head() {
    let fixture = Fixture::new().await;
    let second = fixture.commit_in_worktree("more.txt", "Second step");
    let seen = fixture.observe().await;
    let target = seen.target.clone().unwrap();
    assert_eq!(target.name, "master");
    assert!(seen.fast_forward && !seen.contained);
    assert_eq!((seen.ahead, seen.behind), (2, 0));
    assert_eq!(
        seen.commits
            .iter()
            .map(|c| c.subject.as_str())
            .collect::<Vec<_>>(),
        ["Second step", "Add the feature"]
    );
    assert_eq!(seen.commits[0].sha, second);
    assert!(seen.commits.iter().all(|c| !c.signed));
    fixture.land(&seen).await.unwrap();
    assert_eq!(fixture.head(&fixture.checkout), second);
    assert_eq!(
        std::fs::read_to_string(fixture.checkout.join("more.txt")).unwrap(),
        "Second step"
    );
    // A rerun finds the tip already contained.
    let again = fixture.observe().await;
    assert!(again.contained && again.commits.is_empty());
}

#[tokio::test]
async fn dirty_paths_are_reported_for_both_checkouts_but_ignored_files_are_not() {
    let fixture = Fixture::new().await;
    std::fs::write(fixture.checkout.join(".gitignore"), "build/\n").unwrap();
    run_git(&fixture.checkout, &["add", ".gitignore"]);
    run_git(&fixture.checkout, &["commit", "-qm", "Ignore build"]);
    std::fs::create_dir(fixture.checkout.join("build")).unwrap();
    std::fs::write(fixture.checkout.join("build/out"), "x").unwrap();
    let clean = fixture.observe().await;
    assert!(clean.target_dirty.0.is_empty(), "{:?}", clean.target_dirty);
    std::fs::write(fixture.checkout.join("notes.txt"), "mine").unwrap();
    std::fs::write(fixture.worktree.join("file"), "changed").unwrap();
    let dirty = fixture.observe().await;
    assert_eq!(dirty.target_dirty.0, ["notes.txt"]);
    assert_eq!(dirty.dirty.0, ["file"]);
    // The target moved, so the worktree is no longer a fast-forward.
    assert!(!dirty.fast_forward);
    assert_eq!(dirty.behind, 1);
}

#[tokio::test]
async fn an_unstaged_rename_is_one_dirty_path() {
    let fixture = Fixture::new().await;
    let text = "content\n".repeat(20);
    std::fs::write(fixture.worktree.join("original_name.txt"), text).unwrap();
    run_git(&fixture.worktree, &["add", "original_name.txt"]);
    run_git(&fixture.worktree, &["commit", "-qm", "Add a file"]);
    std::fs::rename(
        fixture.worktree.join("original_name.txt"),
        fixture.worktree.join("renamed.txt"),
    )
    .unwrap();
    run_git(&fixture.worktree, &["add", "-N", "renamed.txt"]);
    assert_eq!(fixture.observe().await.dirty.0, ["renamed.txt"]);
}

#[tokio::test]
async fn a_merge_that_times_out_leaves_no_lock_and_says_so() {
    let fixture = Fixture::new().await;
    let seen = fixture.observe().await;
    let blob = run_git(&fixture.worktree, &["rev-parse", "HEAD:feature.txt"]);
    // Checking out the new file blocks on its content while Git holds the index lock.
    let stalled = crate::worktrees::rebase::tests::StalledObject::new(
        &fixture.checkout.join(".git"),
        blob.trim(),
    );
    let before = fixture.head(&fixture.checkout);
    let error = fast_forward_within(
        &mut GitLog::default(),
        &fixture.checkout,
        &fixture.worktree,
        seen.target.as_ref().unwrap(),
        &seen.tip,
        Duration::from_secs(1),
    )
    .await
    .unwrap_err()
    .to_string();
    stalled.restore();
    assert!(error.contains("timed out"), "{error}");
    assert!(error.contains("may be partly updated"), "{error}");
    assert!(!fixture.checkout.join(".git/index.lock").exists());
    assert_eq!(fixture.head(&fixture.checkout), before);
}

#[tokio::test]
async fn the_merge_never_overwrites_a_dirty_checkout() {
    let fixture = Fixture::new().await;
    std::fs::write(fixture.checkout.join("feature.txt"), "local edit").unwrap();
    let seen = fixture.observe().await;
    let before = fixture.head(&fixture.checkout);
    let error = fixture.land(&seen).await.unwrap_err().to_string();
    assert!(error.contains("merge --ff-only failed"), "{error}");
    assert_eq!(fixture.head(&fixture.checkout), before);
    assert_eq!(
        std::fs::read_to_string(fixture.checkout.join("feature.txt")).unwrap(),
        "local edit"
    );
}

#[tokio::test]
async fn a_target_that_moves_after_the_check_is_never_overwritten() {
    let fixture = Fixture::new().await;
    let seen = fixture.observe().await;
    std::fs::write(fixture.checkout.join("other.txt"), "meanwhile").unwrap();
    run_git(&fixture.checkout, &["add", "other.txt"]);
    run_git(&fixture.checkout, &["commit", "-qm", "Meanwhile"]);
    let moved = fixture.head(&fixture.checkout);
    let error = fixture.land(&seen).await.unwrap_err().to_string();
    assert!(error.contains("moved while land was checking"), "{error}");
    assert_eq!(fixture.head(&fixture.checkout), moved);
}

#[tokio::test]
async fn a_commit_landing_between_the_recheck_and_the_merge_refuses_the_merge() {
    let fixture = Fixture::new().await;
    let seen = fixture.observe().await;
    let (reached, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    PAUSES
        .lock()
        .unwrap()
        .push((fixture.checkout.clone(), reached.clone(), release.clone()));
    let landing = {
        let (checkout, worktree) = (fixture.checkout.clone(), fixture.worktree.clone());
        let seen = seen.clone();
        tokio::spawn(async move {
            fast_forward(
                &mut GitLog::default(),
                &checkout,
                &worktree,
                seen.target.as_ref().unwrap(),
                &seen.tip,
            )
            .await
        })
    };
    reached.notified().await;
    std::fs::write(fixture.checkout.join("other.txt"), "meanwhile").unwrap();
    run_git(&fixture.checkout, &["add", "other.txt"]);
    run_git(&fixture.checkout, &["commit", "-qm", "Meanwhile"]);
    let moved = fixture.head(&fixture.checkout);
    release.notify_one();
    landing.await.unwrap().unwrap_err();
    // `--ff-only` refuses: the new commit is not in the worktree's history.
    assert_eq!(fixture.head(&fixture.checkout), moved);
}

#[tokio::test]
async fn a_planted_post_merge_hook_does_not_run() {
    let fixture = Fixture::new().await;
    let hooks = fixture.repository.join("hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let marker = fixture.checkout.with_extension("hook-ran");
    let hook = hooks.join("post-merge");
    std::fs::write(&hook, format!("#!/bin/sh\ntouch {}\n", marker.display())).unwrap();
    std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let seen = fixture.observe().await;
    fixture.land(&seen).await.unwrap();
    assert_eq!(fixture.head(&fixture.checkout), seen.tip);
    assert!(!marker.exists(), "the post-merge hook ran");
}

#[tokio::test]
async fn a_required_filter_driver_fails_the_merge_closed() {
    let fixture = Fixture::new().await;
    run_git(
        &fixture.checkout,
        &["config", "filter.upper.smudge", "tr a-z A-Z"],
    );
    run_git(&fixture.checkout, &["config", "filter.upper.clean", "cat"]);
    run_git(
        &fixture.checkout,
        &["config", "filter.upper.required", "true"],
    );
    std::fs::write(
        fixture.worktree.join(".gitattributes"),
        "*.txt filter=upper\n",
    )
    .unwrap();
    run_git(&fixture.worktree, &["add", ".gitattributes"]);
    run_git(&fixture.worktree, &["commit", "-qm", "Filter text"]);
    fixture.commit_in_worktree("filtered.txt", "lower case");
    let before = fixture.head(&fixture.checkout);
    // Status or the merge needs the driver; either way Git cannot start it.
    let error = match observe(
        &mut GitLog::default(),
        &fixture.checkout,
        &fixture.worktree,
        &fixture.repository,
    )
    .await
    {
        Ok(seen) => fixture.land(&seen).await.unwrap_err(),
        Err(error) => error,
    }
    .to_string();
    assert!(error.contains("filter or LFS drivers"), "{error}");
    assert_eq!(fixture.head(&fixture.checkout), before);
}

#[tokio::test]
async fn a_target_checked_out_in_another_worktree_is_reported() {
    let fixture = Fixture::new().await;
    let other = fixture.checkout.with_extension("other");
    run_git(
        &fixture.checkout,
        &[
            "worktree",
            "add",
            "-f",
            "-q",
            other.to_str().unwrap(),
            "master",
        ],
    );
    let seen = fixture.observe().await;
    assert_eq!(
        seen.target_elsewhere.map(PathBuf::from),
        Some(other.canonicalize().unwrap())
    );
    drop(std::fs::remove_dir_all(other));
}

#[tokio::test]
async fn pinned_heads_count_new_commits_and_detect_rewrites() {
    let fixture = Fixture::new().await;
    let pinned = fixture.head(&fixture.worktree);
    let tip = fixture.commit_in_worktree("late.txt", "After review");
    let mut log = GitLog::default();
    assert_eq!(
        commits_since(&mut log, &fixture.checkout, &pinned, &tip)
            .await
            .unwrap(),
        Some(1)
    );
    run_git(&fixture.worktree, &["reset", "-q", "--hard", "HEAD~2"]);
    let rewritten = fixture.commit_in_worktree("other.txt", "Rewritten");
    assert_eq!(
        commits_since(&mut log, &fixture.checkout, &pinned, &rewritten)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        commits_since(&mut log, &fixture.checkout, &"0".repeat(40), &rewritten)
            .await
            .unwrap(),
        None
    );
    assert!(log.take().iter().all(|call| call.argv[0] == "git"));
}

#[tokio::test]
async fn signature_headers_mark_commits_signed() {
    let fixture = Fixture::new().await;
    let parent = fixture.head(&fixture.worktree);
    let tree = run_git(&fixture.worktree, &["rev-parse", "HEAD^{tree}"]);
    let raw = format!(
        "tree {}\nparent {parent}\nauthor A <a@example.invalid> 0 +0000\n\
         committer A <a@example.invalid> 0 +0000\ngpgsig -----BEGIN SSH SIGNATURE-----\n \
         abc\n -----END SSH SIGNATURE-----\n\nSigned change\n",
        tree.trim()
    );
    let object = fixture.worktree.with_extension("commit");
    std::fs::write(&object, raw).unwrap();
    let sha = run_git(
        &fixture.worktree,
        &[
            "hash-object",
            "-t",
            "commit",
            "-w",
            object.to_str().unwrap(),
        ],
    );
    run_git(&fixture.worktree, &["reset", "-q", "--hard", sha.trim()]);
    let seen = fixture.observe().await;
    assert_eq!(seen.commits[0].subject, "Signed change");
    assert!(seen.commits[0].signed);
    assert!(!seen.commits[1].signed);
    drop(std::fs::remove_file(object));
}

#[tokio::test]
async fn the_sweep_removes_ignored_output_and_keeps_other_files() {
    let fixture = Fixture::new().await;
    std::fs::write(fixture.worktree.join(".gitignore"), "target/\n").unwrap();
    std::fs::create_dir(fixture.worktree.join("target")).unwrap();
    std::fs::write(fixture.worktree.join("target/out"), "x").unwrap();
    std::fs::write(fixture.worktree.join("keep.txt"), "untracked").unwrap();
    let mut log = GitLog::default();
    sweep_ignored(&mut log, &fixture.worktree).await.unwrap();
    assert!(!fixture.worktree.join("target").exists());
    assert!(fixture.worktree.join("keep.txt").exists());
    assert_eq!(log.take()[0].argv, ["git", "clean", "-fdX"]);
}

#[test]
fn rev_list_header_records_parse_into_commits() {
    let record =
        "\nabc123\ntree t\nparent p\ngpgsig-sha256 x\n continued\n\n    Subject line\n\n    Body\n";
    assert_eq!(
        parse_commit(record),
        LandCommit {
            sha: "abc123".into(),
            subject: "Subject line".into(),
            signed: true,
        }
    );
}
