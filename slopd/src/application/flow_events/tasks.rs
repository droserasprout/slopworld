//! Task events: the task store reports each commit after its disk sync
//! ([`TaskObserver`]); this owner names the event and its actor and appends it to the
//! workspace log. A new task is `task.sent`, a status change `task.status`, reaching
//! `done`, `failed` or `canceled` `task.finished`, a removal `task.removed`. An update
//! that keeps the status (a progress note, gate bookkeeping) is no event.
use super::{WorkspaceLog, actor, event};
use crate::flows::events::{Actor, EventKind};
use crate::tasks::{HOST, Status, Task, TaskObserver};

impl TaskObserver for WorkspaceLog {
    fn persisted(&self, before: Option<(Status, usize)>, task: &Task) {
        let Some(event) = persisted(before, task) else {
            return;
        };
        self.record(event);
    }

    fn retired(&self, task: &Task, by: &str) {
        let removed = EventKind::TaskRemoved {
            task: task.id.clone(),
        };
        self.record(event(project(task), identity_actor(task, by), removed));
    }
}

fn persisted(
    before: Option<(Status, usize)>,
    task: &Task,
) -> Option<crate::flows::events::NewEvent> {
    let Some((status, history)) = before else {
        let sent = EventKind::TaskSent {
            task: task.id.clone(),
            from: task.from.clone(),
            to: task.to.clone(),
        };
        return Some(event(
            project(task),
            actor(&task.from, Some(&task.from_id)),
            sent,
        ));
    };
    if status == task.status {
        return None;
    }
    // The update that changed the status names its sender; a change without a new
    // history entry (restoring a reopened result) is the daemon's.
    let by = if task.history.len() > history {
        task.history
            .last()
            .map_or(Actor::Daemon, |update| sender_actor(task, &update.sender))
    } else {
        Actor::Daemon
    };
    let (id, name) = (task.id.clone(), task.status.name().to_owned());
    let kind = if task.status.is_terminal() {
        EventKind::TaskFinished {
            task: id,
            status: name,
        }
    } else {
        EventKind::TaskStatus {
            task: id,
            status: name,
        }
    };
    Some(event(project(task), by, kind))
}

/// A history sender is a participant's name, `host`, `slopd` or a run label.
fn sender_actor(task: &Task, sender: &str) -> Actor {
    let identity = if sender == task.to {
        Some(task.to_id.as_str())
    } else if sender == task.from {
        Some(task.from_id.as_str())
    } else {
        None
    };
    actor(sender, identity)
}

/// A remover is a participant identity, or `host`.
fn identity_actor(task: &Task, identity: &str) -> Actor {
    if identity == HOST {
        Actor::Host
    } else if identity == task.from_id {
        actor(&task.from, Some(&task.from_id))
    } else if identity == task.to_id {
        actor(&task.to, Some(&task.to_id))
    } else {
        actor(identity, Some(identity))
    }
}

/// Tasks belong to no project; the finish gate's checkout names one when it ran.
fn project(task: &Task) -> String {
    task.gate
        .as_ref()
        .map(|gate| gate.project_id.clone())
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "tasks_tests.rs"]
mod tests;
