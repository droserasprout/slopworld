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
    // A background child would outlive a leader-only kill and write the marker.
    let command = format!("(sleep 2; touch {}) & sleep 30", marker.display());
    let started = Instant::now();
    let ended = execute(
        job(dir.path(), &command, Duration::from_millis(300)),
        cancel,
    )
    .await
    .unwrap();
    assert_eq!(ended, Ended::TimedOut);
    assert!(started.elapsed() < Duration::from_secs(10));
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(
        !marker.exists(),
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
    let ended = tokio::time::timeout(Duration::from_secs(10), run)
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
