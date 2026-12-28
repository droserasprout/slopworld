//! One-shot workers end with their task (SW-714). Finishing a task does not end the agent's
//! session: the CLI stays open at its prompt, so a one-shot worker would otherwise linger,
//! attached to its worktree, until someone stops it. The task store reports each commit
//! ([`TaskObserver`]); when a one-shot worker's task reaches `done`, `failed` or `canceled`,
//! the reaper waits [`GRACE`] for the worker's last words, then stops it, which removes a
//! one-shot worker. It leaves the worker alone if the task was reopened meanwhile (a
//! follow-up) or the worker holds another open task, read again inside the session operation
//! that stops it, so a follow-up either comes first and keeps the worker or finds it gone.
//!
//! The wait lives in memory: at startup every live one-shot worker whose tasks already ended
//! is queued again, and a read or a stop that fails is tried again until the worker is gone or
//! has work.
use super::Application;
use crate::tasks::{Status, Task, TaskObserver, Writer};
use anyhow::Result;
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

/// How long a finished one-shot worker keeps running: its `task finish` call returns and the
/// agent prints its reply before the session goes.
pub(crate) const GRACE: Duration = Duration::from_secs(10);

/// The first and the longest pause before a failed attempt is made again; it doubles between.
pub(super) const RETRY: Duration = Duration::from_secs(10);
const RETRY_MAX: Duration = Duration::from_secs(300);

/// A task that prompted a check of a one-shot worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ended {
    pub(crate) task: String,
    /// The worker's persistent identity (`Task::to_id`), not its name, which may change.
    pub(crate) identity: String,
}

/// The task observer half: commits in, ended one-shot tasks out to [`spawn`]'s loop.
pub(crate) struct OneShotEnds {
    // One token per worker, replaced on each finish (even a follow-up on the same task).
    // Keep tracking it while other work is open so ordinary task ends reset the grace too.
    latest: Mutex<HashMap<String, Arc<Ended>>>,
    sender: mpsc::UnboundedSender<Arc<Ended>>,
    receiver: Mutex<Option<mpsc::UnboundedReceiver<Arc<Ended>>>>,
}

impl OneShotEnds {
    pub(crate) fn new() -> Self {
        let (sender, receiver) = mpsc::unbounded_channel();
        Self {
            latest: Mutex::default(),
            sender,
            receiver: Mutex::new(Some(receiver)),
        }
    }

    fn latest(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Ended>>> {
        self.latest
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn task_ended(&self, task: &Task) {
        let one_shot = task.worker.as_ref().is_some_and(|worker| !worker.durable);
        self.queue(&task.to_id, &task.id, one_shot);
    }

    fn queue(&self, identity: &str, task: &str, one_shot: bool) {
        let mut latest = self.latest();
        if !one_shot && !latest.contains_key(identity) {
            return;
        }
        let ended = Arc::new(Ended {
            task: task.to_owned(),
            identity: identity.to_owned(),
        });
        latest.insert(identity.to_owned(), Arc::clone(&ended));
        drop(latest);
        drop(self.sender.send(ended));
    }

    fn current(&self, ended: &Arc<Ended>) -> bool {
        self.latest()
            .get(&ended.identity)
            .is_some_and(|latest| Arc::ptr_eq(latest, ended))
    }

    fn take_receiver(&self) -> Option<mpsc::UnboundedReceiver<Arc<Ended>>> {
        self.receiver
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }
}

impl TaskObserver for OneShotEnds {
    fn persisted(&self, before: Option<(Status, usize)>, task: &Task, _: &Writer) {
        let was_final = before.is_some_and(|(status, _)| status.is_terminal());
        if task.status.is_terminal() && !was_final && !task.to_id.is_empty() {
            self.task_ended(task);
        }
    }

    fn retired(&self, task: &Task, _: &Writer) {
        if !task.status.is_terminal() && !task.to_id.is_empty() {
            self.task_ended(task);
        }
    }
}

/// Whether the worker is still done after the grace: its task is final and it holds no
/// other open task. A removed task counts as final.
pub(crate) fn still_done(ended: &Ended, tasks: &[Task]) -> bool {
    !tasks
        .iter()
        .any(|task| task.recipient_is(&ended.identity) && !task.status.is_terminal())
}

/// Starts the loop that stops one-shot workers whose task ended, and queues those an earlier
/// daemon left running. Once, at startup.
pub(crate) fn spawn(app: &Application) {
    let Some(mut receiver) = app.services.one_shot_ends.take_receiver() else {
        return;
    };
    let app = app.clone();
    let sweeping = app.clone();
    tokio::spawn(
        async move { until_ok("finding ended one-shot workers", || sweep(&sweeping)).await },
    );
    tokio::spawn(async move {
        while let Some(ended) = receiver.recv().await {
            let app = app.clone();
            tokio::spawn(async move {
                tokio::time::sleep(GRACE).await;
                until_ok("stopping an ended one-shot worker", || reap(&app, &ended)).await;
            });
        }
    });
}

/// Makes `attempt` until it succeeds, pausing longer after each failure.
pub(super) async fn until_ok<T, F: Future<Output = Result<T>>>(
    what: &str,
    mut attempt: impl FnMut() -> F,
) -> T {
    let mut pause = RETRY;
    loop {
        match attempt().await {
            Ok(done) => return done,
            Err(error) => tracing::warn!("{what} failed, trying again: {error:#}"),
        }
        tokio::time::sleep(pause).await;
        pause = pause.saturating_mul(2).min(RETRY_MAX);
    }
}

/// Queues every live one-shot worker whose spawn task ended, including those with extra work.
async fn sweep(app: &Application) -> Result<()> {
    // Snapshot workers first. A task removed during the old daemon's grace
    // period leaves only the adopted session's identity and spawn task ID.
    let workers = app.sessions.one_shot_workers().await;
    let tasks = app.sessions.task_store().all_tasks_async().await?;
    for (identity, task) in workers {
        if !tasks
            .iter()
            .any(|t| t.id == task && !t.status.is_terminal())
        {
            app.services.one_shot_ends.queue(&identity, &task, true);
        }
    }
    Ok(())
}

/// Stops the worker if it is still done. Its tasks are read inside the session operation,
/// which a follow-up's reopen and delivery also hold.
async fn reap(app: &Application, ended: &Arc<Ended>) -> Result<()> {
    let sessions = app.sessions.clone();
    let ended = Arc::clone(ended);
    let ends = app.services.one_shot_ends.clone();
    app.sessions
        .owned_session_operation(async move {
            if !ends.current(&ended) {
                return Ok(());
            }
            // Gone already: stopped by its flow, its sender or the user.
            let Some(session) = sessions.session_cfg_by_identity(&ended.identity).await else {
                ends.latest().remove(&ended.identity);
                return Ok(());
            };
            // A finish publishes before it notifies observers. Read on the writer so a
            // newly visible finish has already replaced the old timer's token.
            let check = Arc::clone(&ended);
            let done = sessions.task_store().run(move |tasks| {
                Ok(still_done(&check, &tasks.visible(&check.identity)))
            }).await?;
            if !done || !ends.current(&ended) {
                return Ok(());
            }
            sessions
                .stop_identity(&session.name, &ended.identity)
                .await?;
            ends.latest().remove(&ended.identity);
            tracing::info!(session = %session.name, task = %ended.task, "one-shot worker stopped after its task ended");
            Ok(())
        })
        .await
}

#[cfg(test)]
#[path = "one_shot_tests.rs"]
mod tests;
