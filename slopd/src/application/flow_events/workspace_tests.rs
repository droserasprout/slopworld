//! The workspace log: ordered appends that wake the engine, reads after a position that
//! survive a reopen, prune and retention, a private file, and appends that fail without
//! failing their caller.
use super::*;
use crate::flows::events::{Actor, CardRef, EventKind};

fn removed(task: &str) -> NewEvent {
    crate::application::flow_events::event(
        "project",
        Actor::Host,
        EventKind::TaskRemoved { task: task.into() },
    )
}

fn log(path: &Path) -> (WorkspaceLog, Arc<Notify>) {
    let appended = Arc::new(Notify::new());
    (
        WorkspaceLog::new(path.to_owned(), appended.clone()),
        appended,
    )
}

fn tasks(events: &[WorkspaceEvent]) -> Vec<String> {
    events
        .iter()
        .map(|event| match &event.kind {
            EventKind::TaskRemoved { task } => task.clone(),
            other => panic!("{other:?}"),
        })
        .collect()
}

#[tokio::test]
async fn appends_read_back_in_order_and_wake_the_engine() {
    let dir = tempfile::tempdir().unwrap();
    let (log, appended) = log(&dir.path().join("events.sqlite3"));
    let first = log.append(removed("a")).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(1), appended.notified())
        .await
        .expect("an append signals");
    let second = log.append(removed("b")).unwrap();
    let third = log.append(removed("c")).unwrap();
    assert!(first < second && second < third);
    let events = log.read_after(0, 10).unwrap();
    assert_eq!(tasks(&events), ["a", "b", "c"]);
    assert_eq!(events[0].outbox, Outbox::Workspace);
    assert_eq!(events[0].project, "project");
    assert_eq!(events[0].actor, Actor::Host);
    assert_eq!(tasks(&log.read_after(first, 1).unwrap()), ["b"]);
    assert!(log.read_after(third, 10).unwrap().is_empty());
}

#[test]
fn a_reopened_log_resumes_from_a_saved_position() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.sqlite3");
    let position = {
        let (log, _) = log(&path);
        log.append(removed("a")).unwrap();
        let position = log.append(removed("b")).unwrap();
        log.append(removed("c")).unwrap();
        position
    };
    let (reopened, _) = log(&path);
    assert_eq!(tasks(&reopened.read_after(position, 10).unwrap()), ["c"]);
    let next = reopened.append(removed("d")).unwrap();
    assert!(next > position);
    assert_eq!(
        tasks(&reopened.read_after(position, 10).unwrap()),
        ["c", "d"]
    );
}

#[test]
fn prune_drops_consumed_events_and_never_reissues_their_sequences() {
    let dir = tempfile::tempdir().unwrap();
    let (log, _) = log(&dir.path().join("events.sqlite3"));
    let a = log.append(removed("a")).unwrap();
    let b = log.append(removed("b")).unwrap();
    log.prune(a).unwrap();
    assert_eq!(tasks(&log.read_after(0, 10).unwrap()), ["b"]);
    log.prune(b).unwrap();
    assert!(log.read_after(0, 10).unwrap().is_empty());
    assert!(log.append(removed("c")).unwrap() > b);
    // Pruning again is harmless.
    log.prune(b).unwrap();
    assert_eq!(tasks(&log.read_after(b, 10).unwrap()), ["c"]);
}

#[test]
fn retention_keeps_the_newest_events_and_none_past_the_cutoff() {
    let dir = tempfile::tempdir().unwrap();
    let (log, _) = log(&dir.path().join("events.sqlite3"));
    let mut old = removed("old");
    old.at_ms = 1;
    log.append(old).unwrap();
    for task in ["a", "b", "c"] {
        log.append(removed(task)).unwrap();
    }
    assert_eq!(log.cap(10, 2).unwrap(), 1);
    assert_eq!(tasks(&log.read_after(0, 10).unwrap()), ["a", "b", "c"]);
    assert_eq!(log.cap(2, 0).unwrap(), 1);
    assert_eq!(tasks(&log.read_after(0, 10).unwrap()), ["b", "c"]);
    assert_eq!(log.cap(2, 0).unwrap(), 0);
}

#[test]
fn the_database_is_private_and_keeps_a_write_ahead_log() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data/events.sqlite3");
    let (log, _) = log(&path);
    log.append(removed("a")).unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let parent = std::fs::metadata(path.parent().unwrap()).unwrap();
    assert_eq!(parent.permissions().mode() & 0o777, 0o700);
    let journal: String = log
        .with(|db| Ok(db.query_row("PRAGMA journal_mode", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(journal, "wal");
}

#[test]
fn board_events_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (log, _) = log(&dir.path().join("events.sqlite3"));
    let card = CardRef {
        id: "c".into(),
        key: "SW-1".into(),
        board: "b".into(),
    };
    let event =
        crate::application::flow_events::event("b", Actor::Host, EventKind::CardRemoved { card });
    log.append(event).unwrap_err();
    assert!(log.read_after(0, 10).unwrap().is_empty());
}

#[tokio::test]
async fn a_failed_append_is_logged_and_the_log_recovers_once_it_can_open() {
    let dir = tempfile::tempdir().unwrap();
    // The data directory is a file: the database cannot open.
    let blocked = dir.path().join("data");
    std::fs::write(&blocked, "not a directory").unwrap();
    let (log, appended) = log(&blocked.join("events.sqlite3"));
    let log = Arc::new(log);
    log.append(removed("lost")).unwrap_err();
    log.record(removed("lost"));
    log.record_async(removed("lost")).await;
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(50), appended.notified())
            .await
            .is_err(),
        "a failed append wakes nobody"
    );
    std::fs::remove_file(&blocked).unwrap();
    log.record(removed("kept"));
    assert_eq!(tasks(&log.read_after(0, 10).unwrap()), ["kept"]);
}
