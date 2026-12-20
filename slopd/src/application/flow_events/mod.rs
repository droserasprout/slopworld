//! The flow event journal's daemon side (SW-690 M1): the two outboxes of
//! `flows::events`, their shared wake-up and retention, and how writers name actors.
//!
//! - The board store writes card events into `flow_events` in each edit's transaction
//!   (`boards::outbox`); [`FlowEvents::board`] reads them.
//! - Tasks, check runs and worktrees append to [`WorkspaceLog`] (`events.sqlite3`) after
//!   their own record commits. An append failure is logged and never fails the change.
//! - [`FlowEvents::appended`] wakes the engine after either outbox grows. The engine owns
//!   read positions (`flows.sqlite3`) and prunes what every consumer has read; retention
//!   here caps each outbox so an absent engine cannot grow it without bound.
pub(crate) mod outbox;
mod tasks;
mod workspace;
pub(crate) use workspace::WorkspaceLog;

use super::boards::{self, BoardOutbox};
use crate::flows::events::{Actor, Cause, EventKind, EventSink, EventSource, NewEvent, Outbox};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::Notify;

/// How often maintenance applies retention.
const CAP_INTERVAL_MS: u64 = 60 * 60 * 1000;

pub(crate) struct FlowEvents {
    /// Tasks, checks, worktrees, decisions and runs.
    pub(crate) workspace: Arc<WorkspaceLog>,
    /// Card events, read from the board store.
    pub(crate) board: Arc<BoardOutbox>,
    /// Signalled (`notify_one`) after an append or a board commit that wrote events.
    #[expect(dead_code, reason = "the flow engine (M2) waits on it")]
    pub(crate) appended: Arc<Notify>,
    /// When retention last ran; zero before the first run.
    capped_ms: Mutex<u64>,
}

impl FlowEvents {
    /// The workspace log at `<data>/events.sqlite3` and the board store's outbox, sharing
    /// `appended`, which the board store must signal (`boards::Store::notifying`).
    pub(crate) fn new(data: &Path, boards: &boards::Store, appended: Arc<Notify>) -> Self {
        Self {
            workspace: Arc::new(WorkspaceLog::new(
                data.join("events.sqlite3"),
                Arc::clone(&appended),
            )),
            board: Arc::new(boards.outbox()),
            appended,
            capped_ms: Mutex::new(0),
        }
    }

    #[expect(dead_code, reason = "the flow engine (M2) reads the outboxes")]
    pub(crate) fn source(&self, outbox: Outbox) -> Arc<dyn EventSource> {
        match outbox {
            Outbox::Board => Arc::clone(&self.board) as Arc<dyn EventSource>,
            Outbox::Workspace => Arc::clone(&self.workspace) as Arc<dyn EventSource>,
        }
    }

    #[expect(
        dead_code,
        reason = "the flows service (M2, M4) appends runs and decisions"
    )]
    pub(crate) fn sink(&self) -> Arc<dyn EventSink> {
        Arc::clone(&self.workspace) as Arc<dyn EventSink>
    }

    /// Retention for both outboxes, at most once per [`CAP_INTERVAL_MS`]; maintenance calls
    /// it every tick. A due run goes to the blocking pool, so the tick never waits on it;
    /// failures are logged and retried at the next interval.
    pub(crate) fn maintain(&self) {
        let now = crate::clock::unix_ms();
        {
            let mut capped = self
                .capped_ms
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if *capped != 0 && now.saturating_sub(*capped) < CAP_INTERVAL_MS {
                return;
            }
            *capped = now;
        }
        let workspace = Arc::clone(&self.workspace);
        let board = Arc::clone(&self.board);
        tokio::task::spawn_blocking(move || cap(&workspace, &board));
    }
}

/// Applies retention to both outboxes now.
fn cap(workspace: &WorkspaceLog, board: &BoardOutbox) {
    let before = outbox::retention_cutoff();
    for (outbox, result) in [
        (
            Outbox::Workspace,
            workspace.cap(outbox::KEEP_EVENTS, before),
        ),
        (Outbox::Board, board.cap(outbox::KEEP_EVENTS, before)),
    ] {
        match result {
            Ok(0) => {}
            Ok(dropped) => {
                tracing::info!(outbox = outbox.as_str(), dropped, "capped flow events");
            }
            Err(error) => tracing::warn!(
                outbox = outbox.as_str(),
                "capping flow events failed: {error:#}"
            ),
        }
    }
}

/// The actor a recorded author name stands for: `host`, `slopd`, a run's `flow:NAME#RUN`,
/// or an agent's session name with its stable identity (`state_id`). The caller resolves
/// `identity` when it authenticates the author; an agent it cannot resolve keeps an empty
/// identity rather than a guessed one.
pub(crate) fn actor(label: &str, identity: Option<&str>) -> Actor {
    if label == crate::tasks::HOST {
        return Actor::Host;
    }
    if label == DAEMON {
        return Actor::Daemon;
    }
    if let Some(Cause { flow, run }) = Actor::run_label(label) {
        return Actor::Run { flow, run };
    }
    Actor::Agent {
        id: identity.unwrap_or_default().to_owned(),
        name: label.to_owned(),
    }
}

/// The actor an authenticated caller stands for: the host for root and browser callers,
/// otherwise the agent its credential names, with the session's stable identity. The name
/// is never parsed as a label, so an agent cannot pass for the daemon or a run.
pub(crate) fn caller(config: &crate::config::Config, cap: &crate::credentials::Cap) -> Actor {
    match cap.principal() {
        None => Actor::Host,
        Some(name) => Actor::Agent {
            id: config
                .session(name)
                .map(|session| session.state_id.clone())
                .unwrap_or_default(),
            name: name.to_owned(),
        },
    }
}

/// The daemon's own author name in board activity and task history.
pub(crate) const DAEMON: &str = "slopd";

/// An event happening now, its cause taken from a run actor.
pub(crate) fn event(project: impl Into<String>, actor: Actor, kind: EventKind) -> NewEvent {
    NewEvent {
        project: project.into(),
        cause: Actor::run_label(&actor.label()),
        actor,
        at_ms: crate::clock::unix_ms(),
        kind,
    }
}

#[cfg(test)]
mod tests;
