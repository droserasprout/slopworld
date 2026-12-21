//! One-shot workers end with their task (SW-714). Finishing a task does not end the agent's
//! session: the CLI stays open at its prompt, so a one-shot worker would otherwise linger,
//! attached to its worktree, until someone stops it. The task store reports each commit
//! ([`TaskObserver`]); when a one-shot worker's task reaches `done`, `failed` or `canceled`,
//! the reaper waits [`GRACE`] for the worker's last words, then stops it, which removes a
//! one-shot worker. It leaves the worker alone if the task was reopened meanwhile (a
//! follow-up) or the worker holds another open task.
use super::Application;
use crate::tasks::{Status, Task, TaskObserver, Writer};
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::mpsc;

/// How long a finished one-shot worker keeps running: its `task finish` call returns and the
/// agent prints its reply before the session goes.
pub(crate) const GRACE: Duration = Duration::from_secs(10);

/// A one-shot worker's task that just reached a final state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ended {
    pub(crate) task: String,
    /// The worker's persistent identity (`Task::to_id`), not its name, which may change.
    pub(crate) identity: String,
}

/// The task observer half: commits in, ended one-shot tasks out to [`spawn`]'s loop.
pub(crate) struct OneShotEnds {
    sender: mpsc::UnboundedSender<Ended>,
    receiver: Mutex<Option<mpsc::UnboundedReceiver<Ended>>>,
}

impl OneShotEnds {
    pub(crate) fn new() -> Self {
        let (sender, receiver) = mpsc::unbounded_channel();
        Self {
            sender,
            receiver: Mutex::new(Some(receiver)),
        }
    }

    fn take_receiver(&self) -> Option<mpsc::UnboundedReceiver<Ended>> {
        self.receiver
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }
}

/// The task of a one-shot worker that this commit moved into a final state.
pub(crate) fn ended(before: Option<(Status, usize)>, task: &Task) -> Option<Ended> {
    let worker = task.worker.as_ref()?;
    let was_final = before.is_some_and(|(status, _)| status.is_terminal());
    (!worker.durable && task.status.is_terminal() && !was_final && !task.to_id.is_empty()).then(
        || Ended {
            task: task.id.clone(),
            identity: task.to_id.clone(),
        },
    )
}

impl TaskObserver for OneShotEnds {
    fn persisted(&self, before: Option<(Status, usize)>, task: &Task, _: &Writer) {
        if let Some(ended) = ended(before, task) {
            // The loop is gone only while the daemon shuts down.
            drop(self.sender.send(ended));
        }
    }

    fn retired(&self, _: &Task, _: &Writer) {}
}

/// Whether the worker is still done after the grace: its task is final and it holds no
/// other open task. A removed task counts as final.
pub(crate) fn still_done(ended: &Ended, tasks: &[Task]) -> bool {
    !tasks
        .iter()
        .any(|task| task.recipient_is(&ended.identity) && !task.status.is_terminal())
}

/// Starts the loop that stops one-shot workers whose task ended. Once, at startup.
pub(crate) fn spawn(app: &Application) {
    let Some(mut receiver) = app.services.one_shot_ends.take_receiver() else {
        return;
    };
    let app = app.clone();
    tokio::spawn(async move {
        while let Some(ended) = receiver.recv().await {
            let app = app.clone();
            tokio::spawn(async move {
                tokio::time::sleep(GRACE).await;
                reap(&app, &ended).await;
            });
        }
    });
}

async fn reap(app: &Application, ended: &Ended) {
    let sessions = &app.sessions;
    let tasks = match sessions.task_store().tasks_for_async(&ended.identity).await {
        Ok(tasks) => tasks,
        Err(error) => {
            tracing::warn!(task = %ended.task, "one-shot worker left running: {error:#}");
            return;
        }
    };
    if !still_done(ended, &tasks) {
        return;
    }
    // Gone already: stopped by its flow, its sender or the user.
    let Some(session) = sessions.session_cfg_by_identity(&ended.identity).await else {
        return;
    };
    match sessions.stop_identity(&session.name, &ended.identity).await {
        Ok(()) => {
            tracing::info!(session = %session.name, task = %ended.task, "one-shot worker stopped after its task ended")
        }
        Err(error) => tracing::debug!(session = %session.name, "one-shot worker stop: {error:#}"),
    }
}

#[cfg(test)]
#[path = "one_shot_tests.rs"]
mod tests;
