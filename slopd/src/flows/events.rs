//! Typed workspace events for flows (SW-690 M1 contract).
//!
//! Each store appends events for its own changes: the board store into an outbox table in
//! `boards.sqlite3`, in the same transaction as the change; tasks after their disk sync, check
//! runs and worktrees when their records are final, decisions and runs from the flows service,
//! all into `events.sqlite3`. Each outbox has its own sequence; the engine keeps a read position
//! per [`Outbox`] (in `flows.sqlite3`), so events during downtime are handled after a restart.
//!
//! Events are facts, not commands: a consumer that misses one re-reads live state (waits check
//! state, not single events). Payloads hold identities and small values, never card text or logs.

use serde::{Deserialize, Serialize};

/// An outbox: an independent append-only sequence with its own read position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outbox {
    /// `boards.sqlite3`, table `flow_events`.
    Board,
    /// `events.sqlite3`, table `events`: tasks, checks, worktrees, decisions, runs.
    Workspace,
}

impl Outbox {
    pub(crate) const ALL: [Outbox; 2] = [Outbox::Board, Outbox::Workspace];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Outbox::Board => "board",
            Outbox::Workspace => "workspace",
        }
    }
}

/// Who caused a change, as recorded on the event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Actor {
    /// The user (root or browser callers acting as host).
    Host,
    /// An agent session: stable identity (`state_id`) and its name at the time.
    Agent { id: String, name: String },
    /// A flow run: `flow:NAME#RUN`.
    Run { flow: String, run: String },
    /// The daemon itself (finish gate verdicts, deadline expiry, maintenance).
    Daemon,
}

impl Actor {
    /// The display form used in board activity and task senders: `host`, the agent's name,
    /// `flow:NAME#RUN`, `slopd`.
    pub(crate) fn label(&self) -> String {
        match self {
            Actor::Host => "host".to_owned(),
            Actor::Agent { name, .. } => name.clone(),
            Actor::Run { flow, run } => format!("flow:{flow}#{run}"),
            Actor::Daemon => "slopd".to_owned(),
        }
    }
}

/// The run that caused an event, for cascade guards. Writers take it from the acting identity
/// (`flow:NAME#RUN`, see [`Actor::Run`]); the engine derives the chain depth from the run's own
/// depth in `flows.sqlite3` and refuses to start past `MAX_CHAIN_DEPTH`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Cause {
    pub(crate) run: String,
    pub(crate) flow: String,
}

impl Actor {
    /// Parses the display form back (`flow:NAME#RUN`), so stores that record authors as text
    /// (board activity, task senders) can attribute their events.
    pub(crate) fn run_label(label: &str) -> Option<Cause> {
        let rest = label.strip_prefix("flow:")?;
        let (flow, run) = rest.rsplit_once('#')?;
        (!flow.is_empty() && !run.is_empty()).then(|| Cause {
            flow: flow.to_owned(),
            run: run.to_owned(),
        })
    }
}

/// An event as stored and read back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct WorkspaceEvent {
    pub(crate) outbox: Outbox,
    /// Sequence within the outbox, strictly increasing, assigned on insert.
    pub(crate) seq: i64,
    /// Project ID the event belongs to.
    pub(crate) project: String,
    pub(crate) actor: Actor,
    pub(crate) cause: Option<Cause>,
    pub(crate) at_ms: u64,
    pub(crate) kind: EventKind,
}

/// An event before it has a sequence (what writers append).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct NewEvent {
    pub(crate) project: String,
    pub(crate) actor: Actor,
    pub(crate) cause: Option<Cause>,
    pub(crate) at_ms: u64,
    pub(crate) kind: EventKind,
}

/// The typed payload. Serialized as `{"kind": "card.moved", ...fields}`; the `kind` column holds
/// [`EventKind::name`] and `payload` the JSON of the whole enum.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub(crate) enum EventKind {
    // ── Board (outbox `board`) ──
    #[serde(rename = "card.created")]
    CardCreated { card: CardRef, column: ColumnRef },
    #[serde(rename = "card.moved")]
    CardMoved {
        card: CardRef,
        from: ColumnRef,
        to: ColumnRef,
    },
    /// `to` is `host`, an agent name, or None when unassigned.
    #[serde(rename = "card.assigned")]
    CardAssigned { card: CardRef, to: Option<String> },
    #[serde(rename = "card.labeled")]
    CardLabeled {
        card: CardRef,
        added: Vec<String>,
        removed: Vec<String>,
    },
    #[serde(rename = "card.commented")]
    CardCommented { card: CardRef, comment: i64 },
    #[serde(rename = "card.checked")]
    CardChecked {
        card: CardRef,
        item: i64,
        done: bool,
    },
    #[serde(rename = "card.linked")]
    CardLinked {
        card: CardRef,
        link_kind: String,
        target: String,
        added: bool,
    },
    /// Title, description or priority changed; `fields` names which.
    #[serde(rename = "card.updated")]
    CardUpdated { card: CardRef, fields: Vec<String> },
    #[serde(rename = "card.archived")]
    CardArchived { card: CardRef, restored: bool },
    #[serde(rename = "card.removed")]
    CardRemoved { card: CardRef },

    // ── Tasks (outbox `workspace`) ──
    #[serde(rename = "task.sent")]
    TaskSent {
        task: String,
        from: String,
        to: String,
    },
    /// Any status change other than finishing (accepted, working, checking, reopened).
    #[serde(rename = "task.status")]
    TaskStatus { task: String, status: String },
    /// Reached `done`, `failed` or `canceled`.
    #[serde(rename = "task.finished")]
    TaskFinished { task: String, status: String },
    #[serde(rename = "task.removed")]
    TaskRemoved { task: String },

    // ── Checks ──
    #[serde(rename = "check.finished")]
    CheckFinished {
        run: String,
        worktree: String,
        check: String,
        status: String,
        passed: bool,
    },

    // ── Worktrees ──
    #[serde(rename = "worktree.created")]
    WorktreeCreated { worktree: String, name: String },
    #[serde(rename = "worktree.removed")]
    WorktreeRemoved { worktree: String, name: String },
    #[serde(rename = "worktree.landed")]
    WorktreeLanded {
        worktree: String,
        target: String,
        tip: String,
    },
    #[serde(rename = "worktree.rebased")]
    WorktreeRebased {
        worktree: String,
        onto: String,
        head: String,
    },

    // ── Decisions (M4) ──
    #[serde(rename = "decision.asked")]
    DecisionAsked { decision: String },
    /// Answered by the user, or by the deadline's default (`by` = `deadline`).
    #[serde(rename = "decision.answered")]
    DecisionAnswered {
        decision: String,
        choice: String,
        by: String,
    },
    #[serde(rename = "decision.withdrawn")]
    DecisionWithdrawn { decision: String },

    // ── Runs (M2) ──
    #[serde(rename = "run.started")]
    RunStarted { run: String, flow: String },
    /// Status `done`, `failed` or `cancelled`.
    #[serde(rename = "run.finished")]
    RunFinished {
        run: String,
        flow: String,
        status: String,
    },
}

impl EventKind {
    /// The dotted name used by trigger filters (`card.moved(...)` matches `card.moved`).
    pub(crate) fn name(&self) -> &'static str {
        match self {
            EventKind::CardCreated { .. } => "card.created",
            EventKind::CardMoved { .. } => "card.moved",
            EventKind::CardAssigned { .. } => "card.assigned",
            EventKind::CardLabeled { .. } => "card.labeled",
            EventKind::CardCommented { .. } => "card.commented",
            EventKind::CardChecked { .. } => "card.checked",
            EventKind::CardLinked { .. } => "card.linked",
            EventKind::CardUpdated { .. } => "card.updated",
            EventKind::CardArchived { .. } => "card.archived",
            EventKind::CardRemoved { .. } => "card.removed",
            EventKind::TaskSent { .. } => "task.sent",
            EventKind::TaskStatus { .. } => "task.status",
            EventKind::TaskFinished { .. } => "task.finished",
            EventKind::TaskRemoved { .. } => "task.removed",
            EventKind::CheckFinished { .. } => "check.finished",
            EventKind::WorktreeCreated { .. } => "worktree.created",
            EventKind::WorktreeRemoved { .. } => "worktree.removed",
            EventKind::WorktreeLanded { .. } => "worktree.landed",
            EventKind::WorktreeRebased { .. } => "worktree.rebased",
            EventKind::DecisionAsked { .. } => "decision.asked",
            EventKind::DecisionAnswered { .. } => "decision.answered",
            EventKind::DecisionWithdrawn { .. } => "decision.withdrawn",
            EventKind::RunStarted { .. } => "run.started",
            EventKind::RunFinished { .. } => "run.finished",
        }
    }

    /// The card a card event is about.
    pub(crate) fn card(&self) -> Option<&CardRef> {
        match self {
            EventKind::CardCreated { card, .. }
            | EventKind::CardMoved { card, .. }
            | EventKind::CardAssigned { card, .. }
            | EventKind::CardLabeled { card, .. }
            | EventKind::CardCommented { card, .. }
            | EventKind::CardChecked { card, .. }
            | EventKind::CardLinked { card, .. }
            | EventKind::CardUpdated { card, .. }
            | EventKind::CardArchived { card, .. }
            | EventKind::CardRemoved { card } => Some(card),
            _ => None,
        }
    }

    /// The task a task event is about.
    pub(crate) fn task(&self) -> Option<&String> {
        match self {
            EventKind::TaskSent { task, .. }
            | EventKind::TaskStatus { task, .. }
            | EventKind::TaskFinished { task, .. }
            | EventKind::TaskRemoved { task } => Some(task),
            _ => None,
        }
    }

    /// The outbox this kind is written to.
    pub(crate) fn outbox(&self) -> Outbox {
        if self.name().starts_with("card.") {
            Outbox::Board
        } else {
            Outbox::Workspace
        }
    }
}

/// A card as named in an event: stable id plus key at the time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CardRef {
    pub(crate) id: String,
    pub(crate) key: String,
    pub(crate) board: String,
}

/// A column as named in an event: id, name, and role (`review`, ...) when it has one. Trigger
/// filters on columns match the role or the name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ColumnRef {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) role: Option<String>,
    /// The role this column's name spells while another column of the board holds it: a
    /// filter on that role means the other column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) shadowed: Option<String>,
}

impl ColumnRef {
    pub(crate) fn matches(&self, filter: &str) -> bool {
        self.role.as_deref() == Some(filter)
            || (self.name.eq_ignore_ascii_case(filter) && self.shadowed.as_deref() != Some(filter))
    }
}

/// Reads an outbox after a position. Implemented by the board store (outbox table) and the
/// workspace event log; the engine owns positions.
pub(crate) trait EventSource: Send + Sync {
    fn outbox(&self) -> Outbox;
    /// Events with `seq > after`, oldest first, at most `limit`.
    fn read_after(&self, after: i64, limit: usize) -> anyhow::Result<Vec<WorkspaceEvent>>;
}

/// Appends to the workspace outbox (`events.sqlite3`). Board events are not appended here: the
/// board store writes them inside its own transactions.
pub(crate) trait EventSink: Send + Sync {
    /// Durable when it returns; returns the assigned sequence.
    fn append(&self, event: NewEvent) -> anyhow::Result<i64>;
}

/// Outbox table schema shared by both databases (the board outbox is named `flow_events`).
pub(crate) const OUTBOX_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS {table} (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL,
    project TEXT NOT NULL,
    actor TEXT NOT NULL,     -- JSON of Actor
    cause TEXT,              -- JSON of Cause
    at_ms INTEGER NOT NULL,
    payload TEXT NOT NULL    -- JSON of EventKind
);
";

#[cfg(test)]
#[path = "events_tests.rs"]
mod tests;
