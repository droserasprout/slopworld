use crate::git::status_with_counts;
use std::path::Path;

fn git(dir: &Path, args: &[&str]) {
    let output = crate::test_support::git()
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

async fn stamp(dir: &Path) -> String {
    let status = status_with_counts(dir, false).await.unwrap().unwrap();
    status.stamp.unwrap()
}

#[tokio::test]
async fn the_stamp_moves_with_anything_the_reply_or_its_counts_show() {
    let dir = crate::test_support::fixture("git-stamp");
    git(&dir, &["init", "-q", "--initial-branch=main"]);
    for name in ["tracked", "staged"] {
        std::fs::write(dir.join(name), "one\n").unwrap();
    }
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-qm", "initial"]);
    std::fs::write(dir.join("tracked"), "two\n").unwrap();
    std::fs::write(dir.join("untracked"), "one\n").unwrap();

    let mut last = stamp(&dir).await;
    assert_eq!(
        stamp(&dir).await,
        last,
        "a settled checkout keeps its stamp"
    );
    let counted = status_with_counts(&dir, true).await.unwrap().unwrap();
    assert_eq!(counted.stamp.as_ref(), Some(&last), "counts are not part");

    let mut moved = async |what: &str| {
        let next = stamp(&dir).await;
        assert_ne!(next, last, "{what}");
        last = next;
    };
    // The same row, with other line counts.
    std::fs::write(dir.join("tracked"), "two\nthree\n").unwrap();
    moved("edit to a modified file").await;
    std::fs::write(dir.join("untracked"), "one\ntwo\n").unwrap();
    moved("edit to an untracked file").await;
    std::fs::write(dir.join("staged"), "two\n").unwrap();
    moved("new change").await;
    git(&dir, &["add", "staged"]);
    moved("staged").await;
    git(&dir, &["commit", "-qm", "staged"]);
    moved("commit").await;
    // The rows stay; only what they are compared with moves.
    git(&dir, &["commit", "-q", "--allow-empty", "-m", "empty"]);
    moved("HEAD").await;
    git(&dir, &["checkout", "-qb", "other"]);
    moved("branch").await;
    std::fs::remove_file(dir.join("untracked")).unwrap();
    moved("removed file").await;
}

#[tokio::test]
async fn a_linked_worktree_follows_its_parent_branch() {
    let dir = crate::test_support::fixture("git-stamp-parent");
    let main = dir.join("main");
    std::fs::create_dir(&main).unwrap();
    git(&main, &["init", "-q", "--initial-branch=main"]);
    git(&main, &["commit", "-q", "--allow-empty", "-m", "initial"]);
    let linked = dir.join("linked");
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            linked.to_str().unwrap(),
        ],
    );
    let before = stamp(&linked).await;
    git(&main, &["commit", "-q", "--allow-empty", "-m", "ahead"]);
    assert_ne!(stamp(&linked).await, before);
}
