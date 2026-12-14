//! Task data and participant identity rules. service owns policy and accepted indexes;
//! records owns the persisted per-task format.

use serde::{Deserialize, Serialize};

/// The user at the keyboard, never a session.
/// Host `slopctl` uses this identity. The daemon accepts it only with the root token.
/// A grant cannot use this identity, regardless of its grantor name.
pub const HOST: &str = crate::shared::protocol::HOST_IDENTITY;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Queued,
    Accepted,
    Working,
    Done,
    Failed,
    Canceled,
}

crate::wire_enum!(Status, {
    Status::Queued => crate::shared::protocol::enums::task_status::QUEUED,
    Status::Accepted => crate::shared::protocol::enums::task_status::ACCEPTED,
    Status::Working => crate::shared::protocol::enums::task_status::WORKING,
    Status::Done => crate::shared::protocol::enums::task_status::DONE,
    Status::Failed => crate::shared::protocol::enums::task_status::FAILED,
    Status::Canceled => crate::shared::protocol::enums::task_status::CANCELED,
});

impl Status {
    /// Whether the task reached a final state.
    /// `prune` may remove these tasks. An inbox excludes them unless requested.
    pub fn is_terminal(self) -> bool {
        matches!(self, Status::Done | Status::Failed | Status::Canceled)
    }
}

/// Resolved by the manager while the session boundary holds identity stable.
pub(crate) struct Participant {
    pub(crate) name: String,
    pub(crate) identity: String,
}

#[cfg(test)]
impl Participant {
    /// A participant whose identity is its name, as test mailboxes are.
    pub(crate) fn named(name: String) -> Self {
        Self {
            identity: name.clone(),
            name,
        }
    }
}

/// Characters of the one-line body a summary keeps: one more than the host's task list
/// shows, so the list can still tell that the body goes on and cut it the same way.
const SUMMARY_CHARS: usize = 161;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub from: String,
    pub to: String,
    /// Authority is explicit and never inferred from a display name.
    pub(crate) from_id: String,
    pub(crate) to_id: String,
    pub body: String,
    pub status: Status,
    pub note: Option<String>,
    /// Accepted updates in commit order, including status-only changes.
    pub history: Vec<TaskUpdate>,
    pub created_ms: u64,
    pub updated_ms: u64,
    /// Present only when a task owns a worker that the daemon started.
    /// The task body remains the source of truth.
    /// The daemon gives the worker this task ID at startup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<WorkerTask>,
}

impl Task {
    fn record_update(&mut self, sender: String, status: Status, note: Option<String>) {
        self.status = status;
        self.note.clone_from(&note);
        self.updated_ms = crate::clock::unix_ms();
        self.history.push(TaskUpdate {
            sender,
            status,
            note,
            timestamp_ms: self.updated_ms,
        });
    }

    /// The task as a list row: the body on one line and cut, without the note or history.
    /// Readers that show a task's text read it whole by ID.
    pub(crate) fn summary(&self) -> Task {
        let mut body = String::new();
        for word in self.body.split_whitespace() {
            if body.len() >= SUMMARY_CHARS * 4 {
                break;
            }
            if !body.is_empty() {
                body.push(' ');
            }
            body.push_str(word);
        }
        if let Some((cut, _)) = body.char_indices().nth(SUMMARY_CHARS) {
            body.truncate(cut);
        }
        Task {
            id: self.id.clone(),
            from: self.from.clone(),
            to: self.to.clone(),
            from_id: self.from_id.clone(),
            to_id: self.to_id.clone(),
            body,
            status: self.status,
            note: None,
            history: Vec::new(),
            created_ms: self.created_ms,
            updated_ms: self.updated_ms,
            worker: self.worker.clone(),
        }
    }

    fn visible_to(&self, identity: &str) -> bool {
        self.sent_by(identity) || self.recipient_is(identity)
    }

    /// The result belongs to the sender, who reads it with `task wait`; only the sender
    /// may remove the record, so a recipient tidying up cannot delete an unread result.
    pub(crate) fn sent_by(&self, identity: &str) -> bool {
        Self::owns(&self.from_id, identity)
    }

    pub(crate) fn recipient_is(&self, identity: &str) -> bool {
        Self::owns(&self.to_id, identity)
    }

    fn owns(recorded: &str, identity: &str) -> bool {
        !recorded.is_empty() && recorded == identity
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskUpdate {
    pub sender: String,
    pub status: Status,
    pub note: Option<String>,
    pub timestamp_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerTask {
    pub session: String,
    pub parent: String,
    /// Persistent workers remain configured after their process exits. One-shot workers do not.
    #[serde(default)]
    pub durable: bool,
}

mod records;
mod service;
#[cfg(test)]
#[path = "tasks_tests.rs"]
mod tests;
pub(crate) use service::{BatchResult, Tasks};

pub(crate) mod io;
