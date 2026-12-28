use crate::git::status_with_counts;
use crate::test_support::run_git;
use std::path::Path;

async fn stamp(dir: &Path) -> String {
    let status = status_with_counts(dir, false).await.unwrap().unwrap();
    status.stamp.unwrap()
}

#[tokio::test]
async fn the_stamp_moves_with_anything_the_reply_or_its_counts_show() {
    let dir = crate::test_support::fixture("git-stamp");
    run_git(&dir, &["init", "-q", "--initial-branch=main"]);
    for name in ["tracked", "staged"] {
        std::fs::write(dir.join(name), "one\n").unwrap();
    }
    run_git(&dir, &["add", "."]);
    run_git(&dir, &["commit", "-qm", "initial"]);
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
    run_git(&dir, &["add", "staged"]);
    moved("staged").await;
    run_git(&dir, &["commit", "-qm", "staged"]);
    moved("commit").await;
    // The rows stay; only what they are compared with moves.
    run_git(&dir, &["commit", "-q", "--allow-empty", "-m", "empty"]);
    moved("HEAD").await;
    run_git(&dir, &["checkout", "-qb", "other"]);
    moved("branch").await;
    std::fs::remove_file(dir.join("untracked")).unwrap();
    moved("removed file").await;
}

#[tokio::test]
async fn a_linked_worktree_follows_its_parent_branch() {
    let dir = crate::test_support::fixture("git-stamp-parent");
    let main = dir.join("main");
    std::fs::create_dir(&main).unwrap();
    run_git(&main, &["init", "-q", "--initial-branch=main"]);
    run_git(&main, &["commit", "-q", "--allow-empty", "-m", "initial"]);
    let linked = dir.join("linked");
    run_git(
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
    run_git(&main, &["commit", "-q", "--allow-empty", "-m", "ahead"]);
    assert_ne!(stamp(&linked).await, before);
}

#[tokio::test]
async fn repository_attributes_move_the_stamp_of_every_checkout() {
    let dir = crate::test_support::fixture("git-stamp-attributes");
    let main = dir.join("main");
    std::fs::create_dir(&main).unwrap();
    run_git(&main, &["init", "-q", "--initial-branch=main"]);
    std::fs::write(main.join("file"), "one\n").unwrap();
    // Before the first commit too.
    let unborn = stamp(&main).await;
    std::fs::create_dir_all(main.join(".git/info")).unwrap();
    let attributes = main.join(".git/info/attributes");
    std::fs::write(&attributes, "other -diff\n").unwrap();
    assert_ne!(stamp(&main).await, unborn);
    run_git(&main, &["add", "."]);
    run_git(&main, &["commit", "-qm", "initial"]);
    let linked = dir.join("linked");
    let path = linked.to_str().unwrap();
    run_git(&main, &["worktree", "add", "-q", "-b", "side", path]);

    for checkout in [&main, &linked] {
        std::fs::write(checkout.join("file"), "one\ntwo\n").unwrap();
        std::fs::remove_file(&attributes).unwrap();
        let before = status_with_counts(checkout, true).await.unwrap().unwrap();
        assert_eq!(before.changes[0].added, Some(1));
        std::fs::write(&attributes, "file -diff\n").unwrap();
        let after = status_with_counts(checkout, true).await.unwrap().unwrap();
        assert_eq!(after.changes[0].added, None, "the counts changed");
        assert_ne!(after.stamp, before.stamp);
    }

    // An edit behind a symlink leaves the link itself as it was.
    let target = main.join(".git/attributes");
    std::fs::write(&target, "file -diff\n").unwrap();
    std::fs::remove_file(&attributes).unwrap();
    std::os::unix::fs::symlink("../attributes", &attributes).unwrap();
    let before = stamp(&main).await;
    std::fs::write(&target, "").unwrap();
    assert_ne!(stamp(&main).await, before);
}
