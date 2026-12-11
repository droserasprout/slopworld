//! The pending list on disk. A writer thread owns saving, so a stalled disk never holds
//! up the caller, which may hold the notification state lock or the session boundary.
//! [`super`] owns the list itself.

use super::NotificationView;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// The pending list and the id counter, so ids stay unique.
#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Stored {
    pub(super) next_id: u64,
    pub(super) pending: Vec<NotificationView>,
}

/// Saves the newest snapshot; one overtaken while the writer is busy is never written.
pub(super) struct Store(Arc<Shared>);

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
}

#[derive(Default)]
struct Queue {
    next: Option<Stored>,
    writing: bool,
    closed: bool,
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Store {
    pub(super) fn new(path: PathBuf) -> Self {
        Self::with_writer(path, write)
    }

    fn with_writer(
        path: PathBuf,
        write: impl Fn(&Path, &Stored) -> Result<()> + Send + 'static,
    ) -> Self {
        let shared = Arc::new(Shared::default());
        let queue = shared.clone();
        std::thread::spawn(move || run(&queue, &path, write));
        Self(shared)
    }

    /// Never waits for the disk. Call in commit order.
    pub(super) fn save(&self, snapshot: Stored) {
        self.0.queue().next = Some(snapshot);
        self.0.wake.notify_all();
    }

    /// Block until every save was attempted, or `limit` passed. Tells which.
    pub(super) fn flush(&self, limit: Duration) -> bool {
        let (queue, _) = self
            .0
            .wake
            .wait_timeout_while(self.0.queue(), limit, |queue| {
                queue.next.is_some() || queue.writing
            })
            .unwrap_or_else(PoisonError::into_inner);
        queue.next.is_none() && !queue.writing
    }
}

impl Drop for Store {
    /// The writer finishes what is queued, then ends.
    fn drop(&mut self) {
        self.0.queue().closed = true;
        self.0.wake.notify_all();
    }
}

fn run(shared: &Shared, path: &Path, write: impl Fn(&Path, &Stored) -> Result<()>) {
    let mut queue = shared.queue();
    loop {
        if let Some(snapshot) = queue.next.take() {
            queue.writing = true;
            drop(queue);
            // Failure keeps the memory copy, which the next change saves again.
            if let Err(error) = write(path, &snapshot) {
                tracing::warn!("saving {}: {error:#}", path.display());
            }
            queue = shared.queue();
            queue.writing = false;
            shared.wake.notify_all();
        } else if queue.closed {
            return;
        } else {
            queue = shared
                .wake
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

fn write(path: &Path, stored: &Stored) -> Result<()> {
    crate::paths::write_atomic(path, &serde_json::to_string(stored)?, Some(0o600))
}

/// An unreadable file starts empty: notifications are not worth refusing to start over.
pub(super) fn load(path: &Path) -> Stored {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Stored::default(),
        Err(error) => {
            tracing::warn!("reading {}: {error}", path.display());
            return Stored::default();
        }
    };
    serde_json::from_slice(&bytes).unwrap_or_else(|error| {
        tracing::warn!("reading {}: {error}", path.display());
        Stored::default()
    })
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
