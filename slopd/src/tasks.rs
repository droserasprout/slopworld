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
    /// The finish gate runs the project checks; the worker's result waits in `Gate`.
    Checking,
    Done,
    Failed,
    Canceled,
}

crate::wire_enum!(Status, {
    Status::Queued => crate::shared::protocol::enums::task_status::QUEUED,
    Status::Accepted => crate::shared::protocol::enums::task_status::ACCEPTED,
    Status::Working => crate::shared::protocol::enums::task_status::WORKING,
    Status::Checking => crate::shared::protocol::enums::task_status::CHECKING,
    Status::Done => crate::shared::protocol::enums::task_status::DONE,
    Status::Failed => crate::shared::protocol::enums::task_status::FAILED,
    Status::Canceled => crate::shared::protocol::enums::task_status::CANCELED,
});

impl Status {
    /// The wire name, as serde writes it.
    pub(crate) fn name(self) -> &'static str {
        use crate::shared::protocol::enums::task_status;
        match self {
            Status::Queued => task_status::QUEUED,
            Status::Accepted => task_status::ACCEPTED,
            Status::Working => task_status::WORKING,
            Status::Checking => task_status::CHECKING,
            Status::Done => task_status::DONE,
            Status::Failed => task_status::FAILED,
            Status::Canceled => task_status::CANCELED,
        }
    }

    /// Whether the task reached a final state.
    /// `prune` may remove these tasks. An inbox excludes them unless requested.
    pub fn is_terminal(self) -> bool {
        matches!(self, Status::Done | Status::Failed | Status::Canceled)
    }
}

/// Told about each task change once it is on disk, by the blocking writer that made it:
/// the flow event journal (`application::flow_events`) turns these into task events, and
/// `application::one_shot` stops one-shot workers whose task ended. An
/// observer cannot fail or undo the change; it handles its own errors.
pub(crate) trait TaskObserver: Send + Sync {
    /// `task` was written by `by`; `before` is its previously accepted status and history
    /// length, `None` for a new task.
    fn persisted(&self, before: Option<(Status, usize)>, task: &Task, by: &Writer);
    /// `task` was removed by `by`.
    fn retired(&self, task: &Task, by: &Writer);
}

/// Who writes a task change. Callers resolve it when they authenticate the request, so a
/// later rename or a reused name cannot change who a change is attributed to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Writer {
    /// An authenticated participant: its stable identity (`host` for the host, the run's
    /// label for a flow run) and its name at the time.
    Participant { identity: String, name: String },
    /// The daemon on its own: finish gate verdicts, worker exits, undoing a reopen.
    Daemon,
}

impl Writer {
    /// The daemon's sender label in task history.
    pub(crate) const DAEMON: &str = "slopd";

    pub(crate) fn host() -> Self {
        Self::Participant {
            identity: HOST.into(),
            name: HOST.into(),
        }
    }

    /// The sender label history records.
    pub(crate) fn label(&self) -> &str {
        match self {
            Self::Participant { name, .. } => name,
            Self::Daemon => Self::DAEMON,
        }
    }

    /// The identity task authority checks; the daemon has none.
    pub(crate) fn identity(&self) -> &str {
        match self {
            Self::Participant { identity, .. } => identity,
            Self::Daemon => "",
        }
    }
}

impl From<&Participant> for Writer {
    fn from(participant: &Participant) -> Self {
        Self::Participant {
            identity: participant.identity.clone(),
            name: participant.name.clone(),
        }
    }
}

// Test mailboxes name participants whose identity is their name.
#[cfg(test)]
impl From<&str> for Writer {
    fn from(name: &str) -> Self {
        Self::Participant {
            identity: name.into(),
            name: name.into(),
        }
    }
}

#[cfg(test)]
impl From<&String> for Writer {
    fn from(name: &String) -> Self {
        Self::from(name.as_str())
    }
}

#[cfg(test)]
impl From<String> for Writer {
    fn from(name: String) -> Self {
        Self::from(name.as_str())
    }
}

/// Resolved by the manager while the session boundary holds identity stable.
#[derive(Clone)]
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

/// Keep one more character of the body and result than the host's list
/// shows so it can mark rows that continue.
const SUMMARY_CHARS: usize = 161;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) turn: Option<WorkerTurn>,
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
    /// The finish gate's record (SW-518). Persisted, so a restart neither resets nor
    /// repeats the attempts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate: Option<Gate>,
    /// Structured result fields the sender declared; a finish must supply each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) result: Vec<result::ResultField>,
    /// The recipient's finished values, checked against `result`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) fields: Option<result::Fields>,
    /// The sender holds this task to its project's finish gate even when the project's
    /// gate is off (a flow's `wait=True`), as long as the project has checks.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) hold_gate: bool,
    /// The project ID the task belongs to, fixed at creation: its recipient's project then,
    /// otherwise its sender's; empty when neither was in one, and in records written before
    /// tasks had a project. Task events carry it (`application::flow_events`); a later move
    /// of either agent does not change it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) project_id: String,
    /// The finished result a follow-up reopen set aside while the task is queued again: the
    /// fields and gate verdict come back if the recipient exits without taking the
    /// follow-up. Any later status change drops it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) set_aside: Option<SetAside>,
}

/// Only the task that launched a hook-enabled worker owns its turns.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub(crate) struct WorkerTurn {
    pub(crate) card_text: Option<String>,
    #[serde(default)]
    pub(crate) prompt: String,
    /// Byte boundary before the generated closing instructions.
    #[serde(default)]
    pub(crate) closing_start: usize,
    pub(crate) id: String,
    pub(crate) reminded: bool,
    #[serde(default)]
    pub(crate) delivery: String,
    pub(crate) mailbox: bool,
    pub(crate) pending: Option<String>,
    pub(crate) stopped_ms: u64,
    /// The provider error that ended the bound turn, until the next submit or Stop.
    #[serde(default)]
    pub(crate) error: Option<String>,
    /// The bound turn was asked once about the commands it left running. Apart from
    /// `reminded`, so that neither question spends the other's attempt.
    #[serde(default)]
    pub(crate) asked: bool,
    /// What the hook of `delivery` was told, for a repeat after a lost reply.
    #[serde(default)]
    pub(crate) reply: Option<String>,
}

impl WorkerTurn {
    /// A follow-up was delivered: whatever the last turn left no longer counts. With
    /// `mailbox` the follow-up is about another task, so its turn does not count either.
    pub(crate) fn expect_followup(&mut self, mailbox: bool) {
        self.id.clear();
        self.pending = None;
        self.error = None;
        self.mailbox = mailbox;
    }
}

/// A reopened task's previous finish, beyond the status and note its history keeps.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SetAside {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) fields: Option<result::Fields>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) passed: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) reason: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(crate) attempts: u32,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde calls skip_serializing_if with a reference"
)]
fn is_zero(count: &u32) -> bool {
    *count == 0
}

/// What a sender sets on a new task besides its participants and body.
#[derive(Debug, Clone, Default)]
pub(crate) struct TaskOptions {
    pub(crate) card_text: Option<String>,
    pub(crate) raw: bool,
    pub(crate) result: Vec<result::ResultField>,
    pub(crate) hold_gate: bool,
    /// The participants' project IDs. The session runtime fills an empty one from the
    /// participant's session; a caller sets one the sessions cannot name yet (a worker
    /// not registered yet, a flow run's project).
    pub(crate) projects: TaskProjects,
}

/// The project IDs of a new task's participants, empty for one in no project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TaskProjects {
    pub(crate) recipient: String,
    pub(crate) sender: String,
}

impl TaskProjects {
    /// The task's project: the recipient's, otherwise the sender's.
    fn task_project(self) -> String {
        if self.recipient.is_empty() {
            self.sender
        } else {
            self.recipient
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gate {
    /// The checkout selected when the round started, even if its worker exits.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub project_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub worktree_id: String,
    /// Names this finish among the task's others. `attempts` cannot: it starts again after a
    /// follow-up, so a slow delivery of an older failure would match a newer one. Empty in
    /// records from before the field.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub round: String,
    /// Failed rounds sent back to the worker so far; a follow-up's reopen starts again.
    #[serde(default)]
    pub attempts: u32,
    /// The check runs of the current round.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<String>,
    /// The worker's result, kept while the checks run.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub finish_note: String,
    /// Why the finish skipped the checks; empty when they ran.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub skipped: String,
    /// The worker exited while its checks ran: a failure cannot go back to it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub worker_exited: bool,
    /// The last round settled the task with passing (or no needed) checks. False when the
    /// checks were skipped or still failed after the retries.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub passed: bool,
    /// Why the gate failed this finish: its verdict's headline, one line. Empty unless the
    /// gate settled the task without passing (failed, or done with the checks exhausted).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    /// A failed round's text the worker has not received yet. Persisted with the round, so
    /// a restart before its delivery sends it again.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hand_back: String,
}

impl Gate {
    /// The headline of a settled round's verdict, for `reason`.
    pub(crate) fn headline(verdict: &str) -> String {
        verdict
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or_default()
            .to_owned()
    }
}

impl Task {
    /// The worker still has to receive the failure of the finish `round`. False once it was
    /// delivered, or the task ended, was finished again or was reopened meanwhile.
    pub(crate) fn owes_hand_back(&self, round: &str) -> bool {
        !self.status.is_terminal()
            && self
                .gate
                .as_ref()
                .is_some_and(|gate| gate.round == round && !gate.hand_back.is_empty())
    }

    fn record_update(&mut self, sender: String, status: Status, note: Option<String>) {
        if (status.is_terminal() || matches!(status, Status::Checking | Status::Queued))
            && let Some(turn) = &mut self.turn
        {
            *turn = WorkerTurn {
                prompt: std::mem::take(&mut turn.prompt),
                closing_start: turn.closing_start,
                ..Default::default()
            };
        }
        self.set_aside = None;
        self.status = status;
        self.note.clone_from(&note);
        // Strictly increasing per task, even when two updates share a millisecond or the
        // wall clock steps back: readers key a task's whole record on its change time.
        self.updated_ms = crate::clock::unix_ms().max(self.updated_ms.saturating_add(1));
        self.history.push(TaskUpdate {
            sender,
            status,
            note,
            timestamp_ms: self.updated_ms,
        });
    }

    /// The task as a list row: the body on one line and cut, with only the first line of a result.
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
            note: self
                .note
                .as_deref()
                .filter(|_| self.status.is_terminal())
                .and_then(|note| note.lines().next())
                .map(|line| line.chars().take(SUMMARY_CHARS).collect()),
            history: Vec::new(),
            created_ms: self.created_ms,
            updated_ms: self.updated_ms,
            worker: self.worker.clone(),
            gate: self.gate.clone(),
            result: self.result.clone(),
            fields: self.fields.clone(),
            hold_gate: self.hold_gate,
            project_id: self.project_id.clone(),
            turn: None,
            set_aside: None,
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
pub(crate) mod result;
mod service;
#[cfg(test)]
#[path = "tasks_tests.rs"]
mod tests;
pub(crate) use service::{BatchResult, GateSettle, Reopened, Tasks};

pub(crate) mod io;
