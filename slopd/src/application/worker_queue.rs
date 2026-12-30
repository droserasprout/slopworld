//! Worker admission state: spawns waiting for a slot under the daemon's running-worker cap.
//! `workers.rs` decides admission while committing a spawn and starts queued spawns from
//! maintenance (`Workers::dispatch_queued`); session owns the running count and lifecycle.
//! The queue lives for the daemon's lifetime: startup recovery fails the tasks of workers a
//! previous daemon left queued, since their panes never existed.
use super::workers::{NewWorktree, RunCaller, WorkerRequest};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// A committed spawn whose session and task exist but whose process has not started.
/// Holding it keeps a new checkout allocated for the worker.
pub(crate) struct QueuedStart {
    pub(super) key: QueuedKey,
    pub(super) parent: String,
    /// The root credential generation a root spawn was admitted under; None for agents.
    pub(super) root_generation: Option<u64>,
    pub(super) project: String,
    pub(super) template: String,
    pub(super) durable: bool,
    pub(super) queued_ms: u64,
    /// The original request, so the start can recheck the caller's current authority.
    pub(super) request: WorkerRequest,
    /// What the user saved in the worker editor during the wait: the most the recheck may
    /// grant. The waiting worker itself has no access, so it cannot leave the queue with any.
    pub(super) ceiling: Option<crate::config::AgentPermissions>,
    pub(super) worktree: Option<NewWorktree>,
}

impl std::fmt::Debug for QueuedStart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QueuedStart")
            .field("key", &self.key)
            .field("parent", &self.parent)
            .field("project", &self.project)
            .field("durable", &self.durable)
            .finish_non_exhaustive()
    }
}

/// The identity a queued start must still match when its slot frees. The session name is
/// the one at enqueue time; the worker is found again by `identity`, so a rename is harmless.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QueuedKey {
    pub(crate) task: String,
    pub(crate) session: String,
    pub(crate) identity: String,
}

/// One queued spawn as `slopctl worker queue` shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QueuedView {
    pub(crate) task: String,
    pub(crate) session: String,
    pub(crate) parent: String,
    pub(crate) project: String,
    pub(crate) template: String,
    pub(crate) durable: bool,
    pub(crate) queued_ms: u64,
}

/// Oldest first. Pushes and pops happen under the exclusive session boundary, so an
/// admission decision and the queue it read cannot change underneath each other.
#[derive(Default)]
pub(crate) struct WorkerQueue {
    entries: Mutex<VecDeque<QueuedStart>>,
    dispatching: Arc<AtomicBool>,
}

/// Ends the single dispatcher's claim when dropped.
pub(super) struct DispatchClaim(Arc<AtomicBool>);

impl Drop for DispatchClaim {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl WorkerQueue {
    fn entries(&self) -> std::sync::MutexGuard<'_, VecDeque<QueuedStart>> {
        self.entries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    /// A spawn starts now only with no cap, or with a free slot and nobody queued ahead.
    pub(crate) fn admits(&self, max_running: u32, running: usize) -> bool {
        max_running == 0 || (self.is_empty() && running < max_running as usize)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.entries().is_empty()
    }

    pub(crate) fn len(&self) -> usize {
        self.entries().len()
    }

    pub(super) fn push_back(&self, entry: QueuedStart) {
        self.entries().push_back(entry);
    }

    pub(super) fn front(&self) -> Option<QueuedKey> {
        self.entries().front().map(|entry| entry.key.clone())
    }

    pub(super) fn keys(&self) -> Vec<QueuedKey> {
        self.entries()
            .iter()
            .map(|entry| entry.key.clone())
            .collect()
    }

    /// Take the entry wherever it stands, for an entry that leaves without starting.
    pub(super) fn take(&self, key: &QueuedKey) -> Option<QueuedStart> {
        let mut entries = self.entries();
        let index = entries.iter().position(|entry| &entry.key == key)?;
        entries.remove(index)
    }

    /// The entry of the worker with this identity.
    pub(super) fn key_of(&self, identity: &str) -> Option<QueuedKey> {
        let entries = self.entries();
        let entry = entries
            .iter()
            .find(|entry| entry.key.identity == identity)?;
        Some(entry.key.clone())
    }

    /// Keep what the user allows the waiting worker at most. False when it left the queue.
    pub(super) fn limit_access(
        &self,
        key: &QueuedKey,
        ceiling: &crate::config::AgentPermissions,
    ) -> bool {
        let mut entries = self.entries();
        let Some(entry) = entries.iter_mut().find(|entry| &entry.key == key) else {
            return false;
        };
        entry.ceiling = Some(ceiling.clone());
        true
    }

    /// The flow run that spawned this entry, if one did.
    pub(super) fn run(&self, key: &QueuedKey) -> Option<RunCaller> {
        let entries = self.entries();
        let entry = entries.iter().find(|entry| &entry.key == key)?;
        entry.request.run.clone()
    }

    /// Entries of the project with this name. A queued request names its project, so the
    /// name must not change while one waits.
    pub(super) fn keys_in(&self, project: &str) -> Vec<QueuedKey> {
        self.entries()
            .iter()
            .filter(|entry| entry.project == project)
            .map(|entry| entry.key.clone())
            .collect()
    }

    /// Take the head only if it is still the entry the caller inspected.
    pub(super) fn pop_front_if(&self, key: &QueuedKey) -> Option<QueuedStart> {
        let mut entries = self.entries();
        if entries.front().is_some_and(|entry| &entry.key == key) {
            entries.pop_front()
        } else {
            None
        }
    }

    /// Queued spawns that start before this task's worker; None when it is not queued.
    pub(crate) fn ahead(&self, task: &str) -> Option<usize> {
        self.entries()
            .iter()
            .position(|entry| entry.key.task == task)
    }

    pub(crate) fn snapshot(&self) -> Vec<QueuedView> {
        self.entries()
            .iter()
            .map(|entry| QueuedView {
                task: entry.key.task.clone(),
                session: entry.key.session.clone(),
                parent: entry.parent.clone(),
                project: entry.project.clone(),
                template: entry.template.clone(),
                durable: entry.durable,
                queued_ms: entry.queued_ms,
            })
            .collect()
    }

    /// One dispatcher at a time; maintenance ticks that find one running do nothing.
    pub(super) fn claim_dispatch(&self) -> Option<DispatchClaim> {
        self.dispatching
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
            .then(|| DispatchClaim(self.dispatching.clone()))
    }
}

#[cfg(test)]
#[path = "worker_queue_tests.rs"]
mod tests;
