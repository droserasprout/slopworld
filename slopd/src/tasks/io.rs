//! Async task-store access. Blocking workers serialize policy, persistence and publication;
//! readers take only the accepted index, so a write's disk sync never delays them.
//! Callers supply an owned lease; this owner has no knowledge of session guards or identities.
#[cfg(test)]
use super::Status;
use super::service::{Accepted, Index, read_index};
use super::{Participant, Task, TaskOptions, WorkerTask, Writer};
use anyhow::{Context, Result, anyhow};
use std::sync::Arc;

/// Blocking workers own task-file access and retain the writer mutex through accepted
/// publication. Readers share the accepted index instead. Test seeding uses the writer.
#[derive(Clone)]
pub(crate) struct TaskStore {
    writer: Arc<std::sync::Mutex<crate::tasks::Tasks>>,
    accepted: Accepted,
}

impl TaskStore {
    /// Bind an operation to the caller's lease before entering the blocking pool.
    pub(crate) fn access(&self, lease: impl Send + 'static) -> TaskIo {
        TaskIo {
            store: self.clone(),
            lease: Box::new(lease),
        }
    }

    pub(crate) async fn load(data: std::path::PathBuf) -> Result<Self> {
        tokio::task::spawn_blocking(move || crate::tasks::Tasks::load_records(&data))
            .await
            .context("task startup owner panicked")?
            .map(Self::new)
    }

    /// Also reports every later task commit to `observer` (the flow event journal, the
    /// one-shot worker reaper).
    pub(crate) fn observe(&self, observer: Arc<dyn crate::tasks::TaskObserver>) {
        // Called at startup, before any operation could have poisoned the lock.
        self.writer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .observe(observer);
    }

    pub(crate) fn new(tasks: crate::tasks::Tasks) -> Self {
        Self {
            accepted: tasks.accepted(),
            writer: Arc::new(std::sync::Mutex::new(tasks)),
        }
    }
}

/// One operation retaining caller-owned authorization through disk and memory commit.
pub(crate) struct TaskIo {
    store: TaskStore,
    lease: Box<dyn Send>,
}

impl TaskIo {
    #[cfg(test)]
    pub(crate) async fn create_task(self, from: String, to: String, body: String) -> Result<Task> {
        self.run(move |tasks| tasks.create(from, to, body)).await
    }

    /// Move the supplied lease into the blocking owner. Request cancellation cannot
    /// release it before disk and accepted-state publication finish.
    pub(crate) async fn run<T: Send + 'static>(
        self,
        operation: impl FnOnce(&mut crate::tasks::Tasks) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let store = self.store.writer;
        let guards = self.lease;
        // A panic inside `operation` may leave the store half-mutated, and its lock stays
        // poisoned: every task call would fail until restart. Restart now; startup reloads it.
        tokio::task::spawn_blocking(move || {
            let _guards = guards;
            let Ok(mut store) = store.lock() else {
                crate::fatal::stop("the task store lock is poisoned");
                return Err(anyhow!("task store lock poisoned"));
            };
            operation(&mut store)
        })
        .await
        .inspect_err(|error| {
            if error.is_panic() {
                crate::fatal::stop("a task store operation panicked");
            }
        })
        .context("task I/O owner panicked")?
    }

    /// Read accepted state without the writer: a write holds the index only to publish,
    /// never across its disk sync. The read sees every write that has answered its caller.
    /// Only for single-task lookups, which copy one record on the runtime worker.
    fn read<T>(self, operation: impl FnOnce(&Index) -> T) -> T {
        let index = read_index(&self.store.accepted);
        operation(&index)
    }

    /// `read` for bulk reads, which copy every matching body and history: they run in the
    /// blocking pool with the lease, so a large mailbox never occupies a runtime worker.
    async fn read_blocking<T: Send + 'static>(
        self,
        operation: impl FnOnce(&Index) -> T + Send + 'static,
    ) -> Result<T> {
        let accepted = self.store.accepted;
        let lease = self.lease;
        tokio::task::spawn_blocking(move || {
            let _lease = lease;
            operation(&read_index(&accepted))
        })
        .await
        .context("task read owner panicked")
    }
    pub(crate) async fn create_owned_async(
        self,
        from: Participant,
        to: Participant,
        body: String,
        worker: Option<WorkerTask>,
        reserved: Vec<String>,
        options: TaskOptions,
    ) -> Result<Task> {
        self.run(move |tasks| {
            tasks.reserve_references(reserved);
            tasks.create_with(from, to, body, worker, options)
        })
        .await
    }
    pub(crate) async fn all_tasks_async(self) -> Result<Vec<Task>> {
        self.read_blocking(Index::all).await
    }
    /// The current revision, with every task unless it equals `known`; as list rows
    /// (`Task::summary`) when `summary` is set.
    pub(crate) async fn all_tasks_since_async(
        self,
        known: Option<String>,
        summary: bool,
    ) -> Result<(String, Option<Vec<Task>>)> {
        self.read_blocking(move |tasks| {
            let revision = tasks.revision();
            let changed = known.as_deref() != Some(revision.as_str());
            let listed = changed.then(|| {
                if summary {
                    tasks.summaries()
                } else {
                    tasks.all()
                }
            });
            (revision, listed)
        })
        .await
    }
    pub(crate) async fn tasks_for_async(self, who: &str) -> Result<Vec<Task>> {
        let who = who.to_owned();
        self.read_blocking(move |tasks| tasks.visible(&who)).await
    }
    pub(crate) async fn task_for_async(self, who: &str, id: &str) -> Result<Option<Task>> {
        Ok(self.read(|tasks| tasks.get(who, id)))
    }
    pub(crate) async fn task_any_async(self, id: &str) -> Result<Option<Task>> {
        Ok(self.read(|tasks| tasks.get_any(id)))
    }
    /// On the writer: identity allocation must also see a task whose write is in flight.
    pub(crate) async fn participant_identities_async(
        self,
    ) -> Result<std::collections::HashSet<String>> {
        self.run(|tasks| Ok(tasks.participant_identities())).await
    }
    /// `who` is the identity the recipient check uses; `by` who writes.
    #[cfg(test)]
    pub(crate) async fn update_task_async(
        self,
        who: &str,
        by: impl Into<Writer>,
        id: &str,
        status: Status,
        note: Option<String>,
    ) -> Result<Task> {
        let (who, by, id) = (who.to_owned(), by.into(), id.to_owned());
        self.run(move |tasks| tasks.update(&who, by, &id, status, note))
            .await
    }
    /// `by`'s identity is the removal's authority.
    pub(crate) async fn remove_task_async(
        self,
        by: impl Into<Writer>,
        id: &str,
        force: bool,
    ) -> Result<Task> {
        let (by, id) = (by.into(), id.to_owned());
        self.run(move |tasks| tasks.remove(by, &id, force)).await
    }
    pub(crate) async fn cancel_tasks_async(
        self,
        who: &str,
        by: impl Into<Writer>,
        ids: &[String],
        force: bool,
    ) -> Result<crate::tasks::BatchResult> {
        let (who, by, ids) = (who.to_owned(), by.into(), ids.to_vec());
        self.run(move |tasks| tasks.cancel_many(&who, by, &ids, force))
            .await
    }
    pub(crate) async fn remove_tasks_async(
        self,
        by: impl Into<Writer>,
        ids: &[String],
        force: bool,
    ) -> Result<crate::tasks::BatchResult> {
        let (by, ids) = (by.into(), ids.to_vec());
        self.run(move |tasks| tasks.remove_many(by, &ids, force))
            .await
    }
    pub(crate) async fn prune_tasks_async(
        self,
        by: impl Into<Writer>,
        all: bool,
    ) -> Result<crate::tasks::BatchResult> {
        let by = by.into();
        self.run(move |tasks| tasks.prune(by, all)).await
    }
    /// The task this call failed; None when it was absent, not this worker's, or already finished.
    pub(crate) async fn fail_worker_async(
        self,
        id: &str,
        identity: &str,
        note: String,
    ) -> Result<Option<Task>> {
        let (id, identity) = (id.to_owned(), identity.to_owned());
        self.run(move |tasks| {
            let finished = tasks
                .get_any(&id)
                .is_some_and(|task| task.status.is_terminal());
            // Only the call that ends the task reports it; repeated evidence is settled.
            Ok(tasks
                .fail_worker(&id, &identity, note)?
                .filter(|_| !finished))
        })
        .await
    }
}

#[cfg(test)]
#[path = "io_tests.rs"]
mod tests;
