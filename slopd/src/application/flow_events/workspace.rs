//! The workspace outbox, `events.sqlite3` beside `boards.sqlite3`: task, check, worktree,
//! decision and run events, appended after their own store has committed. Opened like the
//! board store (0600, write-ahead log, busy timeout) on first use, and reopened after a
//! failure drops the connection. Appends signal the shared [`Notify`] so the engine wakes.
use super::outbox::{self, WORKSPACE_TABLE};
use crate::flows::events::{EventSink, EventSource, NewEvent, Outbox, WorkspaceEvent};
use anyhow::{Context, Result};
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::Notify;

pub(crate) struct WorkspaceLog {
    path: PathBuf,
    db: Mutex<Option<Connection>>,
    appended: Arc<Notify>,
}

impl WorkspaceLog {
    pub(crate) fn new(path: PathBuf, appended: Arc<Notify>) -> Self {
        Self {
            path,
            db: Mutex::default(),
            appended,
        }
    }

    /// Appends without failing the caller: the change it describes has already committed
    /// in its own store, and events are facts a consumer can re-read from that state, so
    /// a lost event must not fail or undo the user's change. The failure is logged.
    pub(crate) fn record(&self, event: NewEvent) {
        let kind = event.kind.name();
        if let Err(error) = self.append(event) {
            tracing::warn!(kind, "appending a workspace event failed: {error:#}");
        }
    }

    /// [`record`](Self::record) off the async runtime: an append waits for a disk sync.
    pub(crate) async fn record_async(self: &Arc<Self>, event: NewEvent) {
        let log = Arc::clone(self);
        if let Err(error) = tokio::task::spawn_blocking(move || log.record(event)).await {
            tracing::warn!("appending a workspace event panicked: {error}");
        }
    }

    /// The last sequence appended: a flow's `wait_event` waits for events after it.
    pub(crate) fn last_seq(&self) -> Result<i64> {
        self.with(|db| outbox::last_seq(db, WORKSPACE_TABLE))
    }

    /// Retention (see [`outbox::cap`]); the maintenance loop calls it.
    pub(crate) fn cap(&self, keep: i64, before_ms: u64) -> Result<usize> {
        self.with(|db| outbox::cap(db, WORKSPACE_TABLE, keep, before_ms))
    }

    fn with<T>(&self, operation: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let mut slot = connection(&self.db);
        let db = match slot.as_mut() {
            Some(db) => db,
            None => slot.insert(open(&self.path)?),
        };
        let result = operation(db);
        if result.is_err() {
            // A connection left mid-transaction or on a replaced file is not reused.
            *slot = None;
        }
        result
    }
}

impl EventSink for WorkspaceLog {
    fn append(&self, event: NewEvent) -> Result<i64> {
        anyhow::ensure!(
            event.kind.outbox() == Outbox::Workspace,
            "{} belongs to the board outbox",
            event.kind.name()
        );
        let seq = self.with(|db| outbox::insert(db, WORKSPACE_TABLE, &event))?;
        // One consumer (the engine): a stored permit covers an append between its reads.
        self.appended.notify_one();
        Ok(seq)
    }
}

impl EventSource for WorkspaceLog {
    fn outbox(&self) -> Outbox {
        Outbox::Workspace
    }

    fn read_after(&self, after: i64, limit: usize) -> Result<Vec<WorkspaceEvent>> {
        self.with(|db| outbox::read_after(db, WORKSPACE_TABLE, Outbox::Workspace, after, limit))
    }

    fn prune(&self, upto: i64) -> Result<()> {
        self.with(|db| outbox::prune(db, WORKSPACE_TABLE, upto).map(drop))
    }
}

/// A poisoned slot drops its connection; the next call reopens it.
fn connection(slot: &Mutex<Option<Connection>>) -> MutexGuard<'_, Option<Connection>> {
    slot.lock().unwrap_or_else(|poisoned| {
        let mut slot = poisoned.into_inner();
        *slot = None;
        slot
    })
}

fn open(path: &Path) -> Result<Connection> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let parent = path
        .parent()
        .context("event database needs a data directory")?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)
        .with_context(|| format!("creating event directory {}", parent.display()))?;
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("creating event database {}", path.display()))?;
    let db = Connection::open(path).context("opening event database")?;
    db.busy_timeout(Duration::from_secs(5))?;
    // As boards: one sync per commit, `synchronous` stays FULL, so an append survives
    // power loss once it returns. Some filesystems cannot hold a write-ahead log.
    match db.pragma_update_and_check(None, "journal_mode", "wal", |r| r.get::<_, String>(0)) {
        Ok(mode) if mode == "wal" => {}
        Ok(mode) => tracing::warn!("event database journal stays in {mode} mode"),
        Err(error) => tracing::warn!("event database journal mode: {error}"),
    }
    outbox::create(&db, WORKSPACE_TABLE)?;
    Ok(db)
}

#[cfg(test)]
#[path = "workspace_tests.rs"]
mod tests;
