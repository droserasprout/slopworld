//! Exercise mutation policy against real indexes and working files.
use super::*;
use crate::shared::wire::Empty;
use crate::test_support::run_git;
use std::fs;

fn file(path: &str, status: &str) -> GitSelection {
    GitSelection {
        path: path.into(),
        status: Some(status.into()),
    }
}

#[tokio::test]
async fn mutations_preserve_selected_paths_and_recheck_discard_state() {
    let fixture = crate::test_support::fixture("mutation");
    let dir: &Path = &fixture;
    let root = dir.to_str().unwrap();
    run_git(dir, &["init", "-q"]);
    run_git(dir, &["config", "user.name", "Test"]);
    run_git(dir, &["config", "user.email", "test@example.invalid"]);
    run_git(dir, &["config", "commit.gpgSign", "false"]);
    let name = ":(glob)*.txt";
    fs::write(dir.join(name), "original").unwrap();
    fs::write(dir.join("other.txt"), "other").unwrap();
    execute(dir, root, Operation::Stage(file(name, "??")))
        .await
        .unwrap();
    execute(dir, root, Operation::Discard(file(name, "??")))
        .await
        .unwrap_err();
    assert_eq!(run_git(dir, &["ls-files"]).trim(), name);
    execute(dir, root, Operation::UnstageAll(Empty {}))
        .await
        .unwrap();
    assert!(run_git(dir, &["ls-files"]).is_empty());
    execute(dir, root, Operation::StageAll(Empty {}))
        .await
        .unwrap();
    execute(dir, root, Operation::Commit("initial".into()))
        .await
        .unwrap();
    fs::write(dir.join(name), "modified").unwrap();
    execute(dir, root, Operation::Discard(file(name, " M")))
        .await
        .unwrap();
    assert_eq!(fs::read(dir.join(name)).unwrap(), b"original");
    fs::create_dir(dir.join("dst")).unwrap();
    run_git(dir, &["--literal-pathspecs", "mv", name, "dst/new"]);
    execute(
        dir,
        root,
        Operation::Unstage(GitSelection {
            path: "dst".into(),
            status: None,
        }),
    )
    .await
    .unwrap();
    assert!(run_git(dir, &["diff", "--cached", "--name-only"]).is_empty());
    std::os::unix::fs::symlink("dst", dir.join("link")).unwrap();
    execute(dir, root, Operation::Discard(file("link", "??")))
        .await
        .unwrap();
    assert!(!dir.join("link").is_symlink());
    assert!(dir.join("dst/new").exists());
}

#[tokio::test]
async fn staging_an_unstaged_rename_stages_both_sides() {
    let fixture = crate::test_support::fixture("mutation-rename");
    let dir: &Path = &fixture;
    let root = dir.to_str().unwrap();
    run_git(dir, &["init", "-q"]);
    run_git(dir, &["config", "user.name", "Test"]);
    run_git(dir, &["config", "user.email", "test@example.invalid"]);
    run_git(dir, &["config", "commit.gpgSign", "false"]);
    fs::write(dir.join("old"), "line\n".repeat(50)).unwrap();
    run_git(dir, &["add", "old"]);
    run_git(dir, &["commit", "-qm", "initial"]);
    fs::rename(dir.join("old"), dir.join("new")).unwrap();
    run_git(dir, &["add", "-N", "new"]);

    let status = crate::git::status(dir).await.unwrap().unwrap();
    assert_eq!(status.changes.len(), 1);
    assert_eq!(status.changes[0].status, " R");
    assert_eq!(status.changes[0].source.as_deref(), Some("old"));

    execute(dir, root, Operation::Stage(file("new", " R")))
        .await
        .unwrap();
    assert_eq!(
        run_git(dir, &["status", "--porcelain"]).trim_end(),
        "R  old -> new"
    );
}

#[tokio::test]
async fn commit_timeout_lets_hooks_clean_up_before_the_forced_kill() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = crate::test_support::fixture("mutation-hook");
    let dir: &Path = &fixture;
    let root = dir.to_str().unwrap();
    run_git(dir, &["init", "-q"]);
    run_git(dir, &["config", "commit.gpgSign", "false"]);
    fs::write(dir.join("a"), "a").unwrap();
    run_git(dir, &["add", "a"]);
    let git_dir = dir.join(".git");
    let hook = git_dir.join("hooks/pre-commit");
    // A lint-staged-style hook: it restores state when asked to stop.
    fs::write(
        &hook,
        format!(
            "#!/bin/sh\ntrap 'echo cleaned > \"{0}/cleaned\"; exit 1' TERM\ntouch \"{0}/started\"\nwhile :; do sleep 0.05; done\n",
            git_dir.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();

    let deadline = Deadline {
        timeout: Duration::from_millis(500),
        grace: Duration::from_secs(10),
    };
    let error = execute_within(dir, root, Operation::Commit("slow".into()), deadline)
        .await
        .unwrap_err();

    assert!(error.to_string().contains("did not finish"), "{error:#}");
    assert!(git_dir.join("started").exists(), "the hook never ran");
    assert!(git_dir.join("cleaned").exists(), "the hook got no SIGTERM");
    assert!(!git_dir.join("index.lock").exists());
    assert!(run_git(dir, &["rev-list", "--all"]).is_empty());
}

#[test]
fn commits_outlast_slow_hooks() {
    let commit = Deadline::for_operation(&Operation::Commit("m".into()));
    assert!(commit.timeout >= Duration::from_secs(10 * 60));
    let stage = Deadline::for_operation(&Operation::StageAll(Empty {}));
    assert!(stage.timeout >= Duration::from_secs(60));
}
