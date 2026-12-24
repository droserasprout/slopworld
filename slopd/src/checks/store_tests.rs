//! Run records survive a restart as interrupted, and only the newest finished runs stay.
use super::*;
use crate::checks::{CheckRun, RunStatus};

fn run(id: &str, worktree: &str, queued_ms: u64, status: RunStatus) -> CheckRun {
    CheckRun {
        id: id.into(),
        project_id: "p".into(),
        worktree_id: worktree.into(),
        queued_ms,
        status,
        ..CheckRun::default()
    }
}

#[tokio::test]
async fn a_restart_marks_unfinished_runs_interrupted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("checks.json");
    let mut store = Store::empty(path.clone());
    store
        .insert(run("a", "w", 1, RunStatus::Running))
        .await
        .unwrap();
    store
        .insert(run("b", "w", 2, RunStatus::Queued))
        .await
        .unwrap();
    store
        .insert(run("c", "w", 3, RunStatus::Passed))
        .await
        .unwrap();

    let reloaded = Store::load(path.clone()).await.unwrap();
    let statuses: Vec<_> = reloaded
        .list("p", None)
        .into_iter()
        .map(|r| (r.id, r.status))
        .collect();
    assert_eq!(
        statuses,
        [
            ("c".into(), RunStatus::Passed),
            ("b".into(), RunStatus::Interrupted),
            ("a".into(), RunStatus::Interrupted),
        ]
    );
    // The change was saved, so a second restart finds nothing to settle.
    let again = Store::load(path).await.unwrap();
    assert_eq!(
        again.get("a").unwrap().detail,
        "the daemon stopped during the run"
    );
}

#[tokio::test]
async fn a_failed_queue_save_keeps_existing_runs_and_logs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("checks.json");
    let mut store = Store::empty(path.clone());
    std::fs::create_dir_all(dir.path().join("checks")).unwrap();
    for index in 0..KEEP {
        store
            .insert(run(
                &format!("r{index}"),
                "w",
                index as u64,
                RunStatus::Passed,
            ))
            .await
            .unwrap();
    }
    let old_log = store.log_path("r0");
    std::fs::write(&old_log, "old run").unwrap();
    // The next atomic write cannot replace a directory with the records file.
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(
        store
            .insert(run("failed-queue", "w", KEEP as u64, RunStatus::Queued))
            .await
            .is_err()
    );
    assert!(store.get("failed-queue").is_none());
    assert_eq!(store.list("p", Some("w")).len(), KEEP);
    assert!(store.get("r0").is_some());
    assert!(old_log.exists());
}

#[tokio::test]
async fn only_the_newest_finished_runs_of_each_worktree_are_kept_with_their_logs() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::empty(dir.path().join("checks.json"));
    std::fs::create_dir_all(dir.path().join("checks")).unwrap();
    store
        .insert(run("live", "w", 0, RunStatus::Running))
        .await
        .unwrap();
    for index in 1..=KEEP as u64 + 2 {
        let id = format!("r{index:02}");
        std::fs::write(store.log_path(&id), "out").unwrap();
        store
            .insert(run(&id, "w", index, RunStatus::Passed))
            .await
            .unwrap();
    }
    store
        .insert(run("other", "x", 0, RunStatus::Failed))
        .await
        .unwrap();
    let kept = store.list("p", Some("w"));
    assert_eq!(kept.len(), KEEP + 1, "the running run is never pruned");
    assert!(store.get("r01").is_none() && store.get("r02").is_none());
    assert!(!store.log_path("r01").exists());
    assert!(store.log_path("r03").exists());
    assert!(store.get("live").is_some() && store.get("other").is_some());
    assert!(
        store
            .update("r22", |run| run.detail = "x".into())
            .await
            .unwrap()
    );
    assert!(!store.update("gone", |_| {}).await.unwrap());
}

#[tokio::test]
async fn a_round_larger_than_the_limit_stays_whole_for_its_waiter() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::empty(dir.path().join("checks.json"));
    let ids: Vec<String> = (0..KEEP + 5).map(|index| format!("r{index:02}")).collect();
    for (index, id) in ids.iter().enumerate() {
        store
            .insert(CheckRun {
                round: "r00".into(),
                ..run(id, "w", index as u64, RunStatus::Queued)
            })
            .await
            .unwrap();
    }
    let now = crate::clock::unix_ms();
    for id in &ids {
        store
            .update(id, |run| {
                run.status = RunStatus::Passed;
                run.ended_ms = now;
            })
            .await
            .unwrap();
    }
    assert!(ids.iter().all(|id| store.get(id).is_some()));

    // Once nobody can still wait on it, the round is pruned like any other.
    for id in &ids {
        store
            .update(id, |run| run.ended_ms = now - ROUND_GRACE_MS - 1)
            .await
            .unwrap();
    }
    assert_eq!(store.list("p", Some("w")).len(), KEEP);
}
