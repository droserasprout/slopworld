//! Task events: the task store reports each commit after its disk sync, with the
//! [`Writer`] its caller authenticated ([`TaskObserver`]); this owner names the event and
//! appends it to the workspace log. A new task is `task.sent`, a status change
//! `task.status`, reaching `done`, `failed` or `canceled` `task.finished`, a removal
//! `task.removed`. An update that keeps the status (a progress note, gate bookkeeping) is
//! no event.
use super::{WorkspaceLog, event};
use crate::flows::events::{Actor, Cause, EventKind, NewEvent};
use crate::tasks::{HOST, Status, Task, TaskObserver, Writer};

impl TaskObserver for WorkspaceLog {
    fn persisted(&self, before: Option<(Status, usize)>, task: &Task, by: &Writer) {
        if let Some(event) = persisted(before, task, by) {
            self.record(event);
        }
    }

    fn retired(&self, task: &Task, by: &Writer) {
        let removed = EventKind::TaskRemoved {
            task: task.id.clone(),
        };
        self.record(event(project(task), writer_actor(by), removed));
    }
}

fn persisted(before: Option<(Status, usize)>, task: &Task, by: &Writer) -> Option<NewEvent> {
    let actor = writer_actor(by);
    let Some((status, _)) = before else {
        let sent = EventKind::TaskSent {
            task: task.id.clone(),
            from: task.from.clone(),
            to: task.to.clone(),
        };
        return Some(event(project(task), actor, sent));
    };
    if status == task.status {
        return None;
    }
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
    Some(event(project(task), actor, kind))
}

/// The writer as an actor. Its identity decides, never its name: an agent named `slopd`
/// stays an agent, and only the store's own writes are the daemon's. A run participant's
/// identity is its `flow:NAME#RUN` label.
fn writer_actor(by: &Writer) -> Actor {
    match by {
        Writer::Daemon => Actor::Daemon,
        Writer::Participant { identity, .. } if identity == HOST => Actor::Host,
        Writer::Participant { identity, name } => match Actor::run_label(identity) {
            Some(Cause { flow, run }) => Actor::Run { flow, run },
            None => Actor::Agent {
                id: identity.clone(),
                name: name.clone(),
            },
        },
    }
}

/// The finish gate's checkout when it ran, otherwise the project the task was created in
/// (`Task::project_id`); empty when neither names one, so no project's flows see it.
fn project(task: &Task) -> String {
    task.gate
        .as_ref()
        .map(|gate| gate.project_id.clone())
        .filter(|project| !project.is_empty())
        .unwrap_or_else(|| task.project_id.clone())
}

#[cfg(test)]
#[path = "tasks_tests.rs"]
mod tests;
