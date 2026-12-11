use super::*;
use std::path::PathBuf;

fn git(dir: &Path, args: &[&str]) {
    let out = crate::test_support::git()
        .args([
            "-c",
            "user.name=slopd-test",
            "-c",
            "user.email=slopd-test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-C",
        ])
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn commit(dir: &Path, file: &str, text: &str, message: &str) {
    std::fs::write(dir.join(file), text).unwrap();
    git(dir, &["add", file]);
    git(dir, &["commit", "-qm", message]);
}

/// A main worktree on `main` and a linked worktree on `feature`.
fn fixture(name: &str) -> (PathBuf, PathBuf) {
    let base = std::env::temp_dir().join(format!("slopd-git-parent-{name}-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&base));
    let main = base.join("main");
    std::fs::create_dir_all(&main).unwrap();
    git(&main, &["init", "-q", "--initial-branch=main"]);
    commit(&main, "shared.txt", "one\n", "initial");
    let linked = base.join("linked");
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feature",
            linked.to_str().unwrap(),
        ],
    );
    // Git reports resolved paths; compare against the same spelling.
    (main.canonicalize().unwrap(), linked.canonicalize().unwrap())
}

#[tokio::test]
async fn the_main_worktree_has_no_parent() {
    let (main, _) = fixture("main");
    assert!(parent(&main, true).await.is_none());
}

#[tokio::test]
async fn a_checkout_with_a_separate_git_directory_has_no_parent() {
    let base = std::env::temp_dir().join(format!("slopd-git-separate-{}", uuid::Uuid::new_v4()));
    let checkout = base.join("checkout");
    std::fs::create_dir_all(&checkout).unwrap();
    let directory = base.join("git");
    git(
        &checkout,
        &[
            "init",
            "-q",
            "--separate-git-dir",
            directory.to_str().unwrap(),
        ],
    );
    commit(&checkout, "file.txt", "one\n", "initial");
    let found = parent(&checkout.canonicalize().unwrap(), true).await;
    std::fs::remove_dir_all(&base).unwrap();
    assert!(found.is_none());
}

#[tokio::test]
async fn a_linked_worktree_lists_its_commits_from_the_merge_base() {
    let (main, linked) = fixture("linked");
    commit(&linked, "shared.txt", "one\ntwo\n", "edit");
    commit(&linked, "added.txt", "new\n", "add");
    git(&linked, &["mv", "added.txt", "moved.txt"]);
    git(&linked, &["commit", "-qm", "move"]);
    // A commit on the parent after the fork is behind, not a reverse change.
    commit(&main, "later.txt", "later\n", "later");

    let found = parent(&linked, true).await.unwrap();
    assert_eq!(found.name, "main");
    assert_eq!(found.ahead, 3);
    assert_eq!(found.behind, 1);
    assert!(!found.truncated);
    assert!(found.counts_complete);
    let rows: Vec<_> = found
        .changes
        .iter()
        .map(|c| (c.path.as_str(), c.status.as_str(), c.added, c.deleted))
        .collect();
    assert_eq!(
        rows,
        vec![
            ("moved.txt", "A ", Some(1), Some(0)),
            ("shared.txt", "M ", Some(1), Some(0)),
        ]
    );
    assert_eq!((found.added, found.deleted), (2, 0));
}

#[tokio::test]
async fn an_even_worktree_reports_the_parent_without_files() {
    let (_, linked) = fixture("even");
    let found = parent(&linked, false).await.unwrap();
    assert_eq!((found.ahead, found.behind), (0, 0));
    assert!(found.changes.is_empty());
}

#[tokio::test]
async fn status_carries_the_parent_and_skips_counts_when_asked() {
    let (_, linked) = fixture("status");
    commit(&linked, "shared.txt", "two\n", "edit");
    let status = crate::git::status_with_counts(&linked, false)
        .await
        .unwrap()
        .unwrap();
    assert!(status.changes.is_empty());
    let found = status.parent.unwrap();
    assert_eq!(found.ahead, 1);
    assert!(!found.counts_complete);
    assert_eq!(found.changes[0].added, None);
}

#[test]
fn a_detached_main_worktree_is_compared_by_commit() {
    let sha = "0123456789abcdef0123456789abcdef01234567";
    let listing = format!(
        "worktree /repo\0HEAD {sha}\0detached\0\0worktree /wt\0HEAD {sha}\0branch refs/heads/x\0\0"
    );
    let found = main_worktree_ref(&listing, Path::new("/wt")).unwrap();
    assert_eq!(found.target, sha);
    assert_eq!(found.name, "0123456");
}

#[test]
fn a_bare_repository_has_no_parent() {
    let listing = "worktree /repo.git\0bare\0\0worktree /wt\0HEAD 1\0branch refs/heads/x\0\0";
    assert!(main_worktree_ref(listing, Path::new("/wt")).is_none());
}

#[test]
fn name_status_reads_renames_and_caps_rows() {
    let (rows, truncated) = parse_name_status("M\0b.rs\0R087\0old.rs\0new.rs\0D\0a.rs\0");
    assert!(!truncated);
    let rows: Vec<_> = rows
        .iter()
        .map(|c| (c.path.as_str(), c.status.as_str(), c.source.as_deref()))
        .collect();
    assert_eq!(
        rows,
        vec![
            ("a.rs", "D ", None),
            ("b.rs", "M ", None),
            ("new.rs", "R ", Some("old.rs")),
        ]
    );

    let many: String = (0..=LIMIT).map(|i| format!("A\0f{i}\0")).collect();
    let (rows, truncated) = parse_name_status(&many);
    assert!(truncated);
    assert_eq!(rows.len(), LIMIT);
}
