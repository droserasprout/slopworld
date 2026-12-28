//! One process per run: its exit code, the time limit and cancellation kill its whole
//! process group, and the log's tail.
use super::*;
use std::time::Instant;

fn job(dir: &std::path::Path, command: &str, timeout: Duration) -> Job {
    Job {
        argv: vec!["/bin/sh".into(), "-c".into(), command.into()],
        secrets: None,
        cwd: dir.to_owned(),
        log: dir.join("logs").join("run.log"),
        timeout,
    }
}

fn never_canceled() -> (
    tokio::sync::watch::Sender<bool>,
    tokio::sync::watch::Receiver<bool>,
) {
    tokio::sync::watch::channel(false)
}

#[tokio::test]
async fn true_and_false_report_their_exit_and_output_goes_to_the_log() {
    let dir = tempfile::tempdir().unwrap();
    let (_keep, cancel) = never_canceled();
    let ended = execute(
        job(
            dir.path(),
            "echo out; echo err >&2; true",
            Duration::from_secs(10),
        ),
        cancel.clone(),
    )
    .await
    .unwrap();
    assert_eq!(ended, Ended::Exited(Some(0)));
    let (text, truncated) = tail(&dir.path().join("logs/run.log"), 1024).await.unwrap();
    assert_eq!((text.as_str(), truncated), ("out\nerr\n", false));
    let failed = execute(job(dir.path(), "exit 3", Duration::from_secs(10)), cancel)
        .await
        .unwrap();
    assert_eq!(failed, Ended::Exited(Some(3)));
}

#[tokio::test]
async fn the_time_limit_kills_the_whole_process_group() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("survived");
    let (_keep, cancel) = never_canceled();
    // A background child would outlive a leader-only kill and go on writing.
    let command = format!(
        "(while :; do echo x >> {}; sleep 0.05; done) & sleep 60",
        marker.display()
    );
    let started = Instant::now();
    let ended = execute(job(dir.path(), &command, Duration::from_secs(1)), cancel)
        .await
        .unwrap();
    assert_eq!(ended, Ended::TimedOut);
    assert!(started.elapsed() < Duration::from_secs(30));
    // Killed processes may take a moment to go.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let written = std::fs::read(&marker).unwrap_or_default().len();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        std::fs::read(&marker).unwrap_or_default().len(),
        written,
        "a process of the group survived the time limit"
    );
}

#[tokio::test]
async fn cancellation_kills_a_running_check() {
    let dir = tempfile::tempdir().unwrap();
    let (sender, cancel) = never_canceled();
    let run = tokio::spawn(execute(
        job(dir.path(), "sleep 30", Duration::from_secs(60)),
        cancel,
    ));
    tokio::time::sleep(Duration::from_millis(200)).await;
    sender.send(true).unwrap();
    let ended = tokio::time::timeout(Duration::from_secs(20), run)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(ended, Ended::Canceled);
}

#[tokio::test]
async fn the_tail_keeps_only_the_end_of_a_long_log() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("long.log");
    std::fs::write(&log, "a".repeat(100) + "end").unwrap();
    let (text, truncated) = tail(&log, 5).await.unwrap();
    assert_eq!((text.as_str(), truncated), ("aaend", true));
    assert_eq!(
        tail(&dir.path().join("none.log"), 5).await.unwrap(),
        (String::new(), false)
    );
}

/// The real launch path, where bwrap works: the check sees no daemon credential, writes the
/// worktree, and cannot write Git metadata.
#[test]
fn a_check_runs_in_the_sandbox_without_credentials_or_git_writes() {
    let Some(_root) = crate::test_support::isolated() else {
        return;
    };
    let usable = std::process::Command::new("bwrap")
        .args(["--ro-bind", "/", "/", "--unshare-net", "true"])
        .status()
        .is_ok_and(|status| status.success());
    if !usable {
        return;
    }
    let repo = crate::worktrees::tests::repo();
    let tree = repo.with_extension("trees").join("feature");
    std::fs::create_dir_all(tree.parent().unwrap()).unwrap();
    crate::test_support::run_git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feature",
            tree.to_str().unwrap(),
        ],
    );
    let common = repo.join(".git").canonicalize().unwrap();
    let project = crate::config::ProjectCfg {
        worktree_repository: Some(common.clone()),
        ..crate::config::ProjectCfg::at("repo", tree.to_string_lossy().into_owned())
    };
    let mut cfg = crate::config::Config::default();
    cfg.daemon.token = "root-secret".into();
    let command = format!(
        "echo token=$SLOPD_TOKEN; touch made; if touch {}/probe 2>/dev/null; then echo git-writable; fi",
        common.display()
    );
    let session = crate::sandbox::check_session(&project, "checks-test", &command, false);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let (ended, log) = runtime.block_on(async {
        let plan = crate::sandbox::prepare_check(
            &cfg,
            &project,
            crate::worktrees::Store::default(),
            session,
        )
        .await
        .unwrap();
        let log = tree.with_extension("log");
        let (_keep, cancel) = never_canceled();
        let ended = execute(
            Job {
                argv: plan.lower(),
                secrets: plan.secrets,
                cwd: tree.clone(),
                log: log.clone(),
                timeout: Duration::from_secs(60),
            },
            cancel,
        )
        .await
        .unwrap();
        (ended, tail(&log, 4096).await.unwrap().0)
    });
    assert_eq!(ended, Ended::Exited(Some(0)), "{log}");
    assert!(log.contains("token=\n"), "{log}");
    assert!(!log.contains("git-writable"), "{log}");
    assert!(tree.join("made").exists());
    assert!(!common.join("probe").exists());
}

#[tokio::test]
async fn a_job_canceled_before_its_spawn_never_runs() {
    let dir = tempfile::tempdir().unwrap();
    let (sender, cancel) = never_canceled();
    sender.send(true).unwrap();
    // Starting it at all would be an error.
    let mut job = job(dir.path(), "", Duration::from_secs(10));
    job.argv = vec![dir.path().join("missing").display().to_string()];
    assert_eq!(execute(job, cancel).await.unwrap(), Ended::Canceled);
}
