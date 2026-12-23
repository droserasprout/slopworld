//! What the engine loop needs from the rest of the daemon, as one trait: the flow store's
//! read side (saved flows, modes, owners, grants), the decisions an uncertain call raises,
//! the event outboxes, run pushes and the clock. `flows::engine::daemon` implements it over the
//! application services; the engine's tests implement it in memory.
//!
//! Calls (reads that resolve inputs, effects) are not here: they go through the engine's
//! `Executor` (`flows::exec`), the same one that runs flow calls.

use std::sync::Arc;

use futures::future::BoxFuture;
use serde_json::Value as Json;
use tokio::sync::Notify;

use super::evaluate::Sources;
use crate::config::AgentPermissions;
use crate::flows::api::decl::{FlowDecl, LimitsSpec};
use crate::flows::events::{Actor, EventSource, NewEvent, Outbox, WorkspaceEvent};
use crate::flows::exec::RunContext;
use crate::flows::store::FlowMode;

/// A saved flow as the store holds it now: one snapshot, its files and settings read together
/// under the store's write lock. A start admits exactly this snapshot: its caller, approval,
/// mode and grant are judged on it, and its sources are what the run pins.
#[derive(Clone, Debug)]
pub(crate) struct FlowEntry {
    pub(crate) project: String,
    pub(crate) name: String,
    pub(crate) mode: FlowMode,
    /// Host, or the agent that wrote it (stable identity and name).
    pub(crate) owner: Actor,
    /// The saved version passed every check and test.
    pub(crate) valid: bool,
    /// `<name>.star` and the project's other flow files `load()` may name (never test files).
    pub(crate) sources: Sources,
    /// The saved version's `flow(...)` declaration; `None` when its top level does not declare.
    pub(crate) declaration: Option<FlowDecl>,
    /// The flow needs the user's approval to run On and does not have it (dry runs need
    /// none, but an agent dry-runs another's flow only once approved).
    pub(crate) approval_pending: bool,
    /// What its runs may do: the owner's current permissions narrowed by this version's
    /// limits, with `host_commands` per [`host_commands`]; or why they cannot act.
    pub(crate) grant: Result<Grant, Gone>,
}

impl FlowEntry {
    /// The entry file's path in [`FlowEntry::sources`].
    pub(crate) fn entry(&self) -> String {
        format!("{}.star", self.name)
    }
}

/// What a run of a flow may do now: its owner's current permissions narrowed by the flow's
/// `limits()`, the commands `host.run` may execute (owner grant ∩ flow limits), and the
/// owner's worker policy, all read for one owner in one read.
#[derive(Clone, Debug, Default)]
pub(crate) struct Grant {
    pub(crate) permissions: AgentPermissions,
    pub(crate) host_commands: Vec<String>,
    /// The owner's worker policy (the host's: every template). A queued worker a run spawned
    /// takes its parent's policy from here at dispatch, beside `permissions`.
    pub(crate) workers: crate::config::WorkerPolicy,
}

/// The commands a flow's `host.run` may execute: a host-owned flow's own
/// `limits(host_commands=)`; an agent-owned flow's owner's `host_commands` permission ∩ those
/// limits. `owner_commands` is what the flow store exposes for the owner (ignored for the host).
pub(crate) fn host_commands(
    owner: &Actor,
    owner_commands: &[String],
    limits: &[String],
) -> Vec<String> {
    match owner {
        Actor::Host => limits.to_vec(),
        _ => limits
            .iter()
            .filter(|command| owner_commands.contains(command))
            .cloned()
            .collect(),
    }
}

/// A start's hold on the store ([`EngineHost::hold`]): released when dropped.
pub(crate) type Held = Box<dyn Send>;

/// Whose grant a run acts with: its stored owner and pinned limits.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RunGrant<'a> {
    pub(crate) project: &'a str,
    pub(crate) flow: &'a str,
    /// The owner the run started under: host or an agent by stable identity.
    pub(crate) owner: &'a Actor,
    /// The `limits()` of the version the run pinned.
    pub(crate) limits: &'a LimitsSpec,
}

/// A grant read: the grant, why runs can no longer act, or (outer `Err`) a failed read.
pub(crate) type Granted = anyhow::Result<Result<Grant, Gone>>;

/// Why a flow's runs can no longer act: they fail at their next step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Gone {
    /// The run pinned no limits at its start (a run from before limits were pinned): its
    /// permissions cannot be narrowed, so it does not act.
    Unpinned,
    /// The flow was deleted (or its file removed).
    Flow,
    /// Its saved version, checked, declares no flow (`flow(...)` removed or never there).
    Undeclared,
    /// The owning agent no longer exists under any name.
    Owner(String),
}

impl Gone {
    pub(crate) fn message(&self) -> String {
        match self {
            Gone::Unpinned => {
                "the run has no pinned limits to act within; start it again".to_owned()
            }
            Gone::Flow => "the flow was deleted".to_owned(),
            Gone::Undeclared => "the flow's saved version no longer declares a flow".to_owned(),
            Gone::Owner(name) => format!("the flow's owner {name} no longer exists"),
        }
    }
}

/// A live worker a flow's run spawned: the run (from its parent `flow:NAME#RUN`) and its
/// agent's stable identity, as a spawn's `Worker.agent.id` names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LiveWorker {
    pub(crate) run: String,
    pub(crate) agent: String,
}

/// A decision for an uncertain call: retry, skip, or cancel the run.
#[derive(Clone, Debug)]
pub(crate) struct UncertainAsk {
    pub(crate) project: String,
    pub(crate) run: String,
    pub(crate) flow: String,
    pub(crate) idx: usize,
    pub(crate) title: String,
    pub(crate) body: String,
}

/// Where a decision stands, as the engine reads it back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DecisionStatus {
    Open,
    /// Answered by the user or, at its deadline, by its default; `at_ms` is the stored time
    /// of the answer.
    Answered {
        choice: String,
        at_ms: u64,
    },
    /// Withdrawn, expired without a default, or gone.
    Closed,
}

pub(crate) trait EngineHost: Send + Sync + 'static {
    /// Milliseconds since the epoch.
    fn now_ms(&self) -> u64;

    // ── Flow store ──

    /// A saved flow by project ID and name; `None` when there is none.
    fn flow<'a>(
        &'a self,
        project: &'a str,
        name: &'a str,
    ) -> BoxFuture<'a, anyhow::Result<Option<FlowEntry>>>;

    /// Every saved flow whose mode is not Off.
    fn active_flows(&self) -> BoxFuture<'_, anyhow::Result<Vec<FlowEntry>>>;

    /// Holds the store's write lock for a start's commit, once `flow` still exists: a delete
    /// (which refuses while runs are live) cannot pass between the check and the insert. None
    /// when the flow is gone.
    fn hold<'a>(
        &'a self,
        project: &'a str,
        flow: &'a str,
    ) -> BoxFuture<'a, anyhow::Result<Option<Held>>>;

    /// What a run may do now: the owner it started under (by stable identity, never the
    /// flow's current owner) with its current permissions, narrowed by `limits` (the version
    /// the run pinned), or why it cannot act at all. The outer `Err` is a read that failed (a
    /// busy store): the step is retried, never failed.
    fn grant<'a>(&'a self, run: RunGrant<'a>) -> BoxFuture<'a, Granted>;

    /// Live workers that runs of this flow spawned (for `limits(live_workers=)`), each with
    /// the run that spawned it and its agent's stable identity.
    fn live_workers<'a>(
        &'a self,
        project: &'a str,
        flow: &'a str,
    ) -> BoxFuture<'a, Vec<LiveWorker>>;

    // ── Events ──

    fn source(&self, outbox: Outbox) -> Arc<dyn EventSource>;

    /// Signalled after either outbox grows.
    fn appended(&self) -> Arc<Notify>;

    /// Appends a run event to the workspace outbox (`run.started`, `run.finished`). A failure
    /// is logged; it never fails the run.
    fn record_event(&self, event: NewEvent) -> BoxFuture<'_, ()>;

    /// The `event` value a flow reads for a trigger event, read with the run's scope.
    fn event_value<'a>(
        &'a self,
        ctx: &'a RunContext,
        event: &'a WorkspaceEvent,
    ) -> BoxFuture<'a, anyhow::Result<Json>>;

    // ── Decisions ──

    /// Asks the user about an uncertain call; returns the decision's id.
    fn ask(&self, ask: UncertainAsk) -> BoxFuture<'_, anyhow::Result<String>>;

    /// The open decision an earlier ask raised about call `idx` of `run`, if any (a step cut
    /// off between asking and parking asks no second time).
    fn open_uncertain<'a>(
        &'a self,
        run: &'a str,
        idx: usize,
    ) -> BoxFuture<'a, anyhow::Result<Option<String>>>;

    fn decision<'a>(&'a self, id: &'a str) -> BoxFuture<'a, anyhow::Result<DecisionStatus>>;

    /// Withdraws an open decision (the user acted on the run directly, or its wait timed
    /// out); closed ones stay. True when this withdrew it; false when it had already closed
    /// (answered, withdrawn, expired) or is gone, which the caller reads back.
    fn withdraw<'a>(&'a self, id: &'a str) -> BoxFuture<'a, anyhow::Result<bool>>;

    /// Withdraws an ended run's open decisions. `Err`: not all were; the run's pending
    /// cleanup tries again.
    fn withdraw_run<'a>(&'a self, run: &'a str) -> BoxFuture<'a, anyhow::Result<()>>;

    // ── Pushes ──

    /// These runs changed (status, wait, journal): `RunsChanged` for root sockets.
    fn runs_changed(&self, runs: Vec<String>);
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
