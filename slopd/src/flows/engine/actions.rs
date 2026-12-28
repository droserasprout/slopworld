//! Actions on a run. The user or a permitted agent can cancel it, retry or skip an uncertain
//! call, or reassign fix tasks to another agent. Only the user can remove ended runs. The routes
//! and an uncertain call's decision both end here.
//!
//! - **Cancel** ends the run outside its lane, under the run's lock (`Engine::run_locks`),
//!   which a step holds from its final guard until the call it guards has started: a call
//!   either never starts or started before the cancel ends the run. A call executing
//!   meanwhile finds the run ended when it records (`step`), and the executor's cleanup runs
//!   again there for what that call opened. The executor withdraws the run's decisions and
//!   cancels open tasks it sent; agents and worktrees it created stay.
//! - **Cleanup** of an ended run is marked pending in the transaction that ends it, when it was
//!   cancelled, a question of it is open or its spawns still hold open reservations. The run's lane, after any call of
//!   the run returned, settles those reservations against the flow's live workers (under the
//!   flow's capacity lock), withdraws its questions, runs the executor's cleanup for a cancelled
//!   run, and clears the mark once all completed. A crash or a failure leaves it to the lane and to recovery,
//!   which retry it (it is idempotent) until it completes.
//! - **Retry** and **skip** apply only to an uncertain call and run in the run's lane, so they
//!   never interleave with a step. The uncertain decision is withdrawn first: an answer the
//!   Inbox stored before that wins, and the action is refused; a withdrawal that fails refuses
//!   it too and keeps the wait. A retried spawn is held against the flow's worker limits
//!   again, read from a replay that reached it.
//! - **Reassign** sets the agent override the next calls read.
//! - **Remove** deletes ended runs with everything stored under them (`runs::remove_runs` decides
//!   which must stay). It needs no lane or run lock: an ended run whose lane still owes work has
//!   its cleanup pending, which keeps it.

use std::sync::Arc;

use serde_json::Value as Json;
use tokio::sync::oneshot;

use super::capacity::{self, WorkerCaps};
use super::host::DecisionStatus;
use super::runs::{self, Finish, Removal, RunRow, Settle};
use super::service::{Engine, Wake};
use super::step::{Resumed, context, flow_key, uncertain_wait};
use crate::flows::events::Actor;
use crate::flows::exec::{Executor, RunContext};
use crate::flows::store::{self, JournalState, RunStatus, WaitSpec};

/// The answers an uncertain call's decision offers, in order.
pub(crate) const UNCERTAIN_CHOICES: [(&str, &str); 3] = [
    ("retry", "Retry the call"),
    ("skip", "Skip it"),
    ("cancel", "Cancel the run"),
];

/// A run action (`RunAction.action`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RunAction {
    Cancel,
    Retry,
    Skip,
    /// The resolved `Agent` value fix tasks go to.
    Reassign(Json),
}

/// The actions that run in a run's lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    Retry,
    Skip,
}

#[derive(Debug)]
pub(crate) enum ActError {
    NotFound,
    /// The run is not in a state the action applies to (ended, not uncertain).
    Conflict(String),
    /// The engine cannot act now (stopping).
    Unavailable(String),
    Internal(anyhow::Error),
}

impl std::fmt::Display for ActError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ActError::NotFound => f.write_str("no such run"),
            ActError::Conflict(message) | ActError::Unavailable(message) => f.write_str(message),
            ActError::Internal(error) => write!(f, "{error:#}"),
        }
    }
}

impl From<anyhow::Error> for ActError {
    fn from(error: anyhow::Error) -> Self {
        ActError::Internal(error)
    }
}

impl<X: Executor + 'static> Engine<X> {
    /// Applies `action` to `run` for `by`; returns the run as it stands after. Owned: a caller
    /// dropped after the commit must not leave the change without its event and push.
    pub(crate) async fn act(
        self: &Arc<Self>,
        run: &str,
        action: RunAction,
        by: &Actor,
    ) -> Result<RunRow, ActError> {
        let (engine, run, by) = (Arc::clone(self), run.to_owned(), by.clone());
        tokio::spawn(async move { engine.act_owned(&run, action, &by).await })
            .await
            .map_err(|error| ActError::Internal(error.into()))?
    }

    async fn act_owned(
        self: &Arc<Self>,
        run: &str,
        action: RunAction,
        by: &Actor,
    ) -> Result<RunRow, ActError> {
        let row = self.load_live(run).await?;
        let Some(row) = row else {
            return Err(match self.load(run).await? {
                Some(_) => ActError::Conflict(format!("run {run} has already ended")),
                None => ActError::NotFound,
            });
        };
        match action {
            RunAction::Cancel => {
                if !self.cancel_run(&row, by).await? {
                    return Err(ActError::Conflict(format!("run {run} has already ended")));
                }
            }
            RunAction::Reassign(agent) => {
                let (id, now) = (row.id.clone(), self.host.now_ms());
                self.db(move |db| runs::set_agent_override(db, &id, Some(&agent), now))
                    .await
                    .map_err(|error| {
                        tracing::debug!(run, "reassigning: {error:#}");
                        ActError::Conflict(format!("run {run} has already ended"))
                    })?;
                self.changed(vec![row.id.clone()]);
            }
            RunAction::Retry | RunAction::Skip => {
                let act = if action == RunAction::Retry {
                    Act::Retry
                } else {
                    Act::Skip
                };
                let (reply, replied) = oneshot::channel();
                self.wake(run, Wake::Act(act, reply));
                replied.await.map_err(|oneshot::error::RecvError { .. }| {
                    ActError::Unavailable("the flow engine stopped before acting".to_owned())
                })??;
            }
        }
        self.load(run).await?.ok_or(ActError::NotFound)
    }

    /// Removes the ended runs among `ids` for good, then pushes those that went and the children
    /// they left. Dropped between the two, it would leave the change unannounced: the caller
    /// owns it to its end.
    pub(crate) async fn remove_runs(&self, ids: Vec<String>) -> anyhow::Result<Removal> {
        // Not synced: the user waits for it, a loaded disk takes seconds to sync, and a removal
        // that a power loss undoes only has to be asked for again.
        let removal = self
            .db(move |db| store::without_sync(db, |db| runs::remove_runs(db, &ids)))
            .await?;
        if !removal.removed.is_empty() {
            self.changed([&removal.removed[..], &removal.detached].concat());
        }
        Ok(removal)
    }

    async fn load(&self, run: &str) -> anyhow::Result<Option<RunRow>> {
        let id = run.to_owned();
        self.db(move |db| runs::load_run(db, &id)).await
    }

    /// Ends a live run as cancelled, outside its lane, under the run's lock: a step between
    /// its final guard and its call's start finishes that first. Its lane finishes the
    /// cleanup (after any call of it returned); while that lane is busy in a call, which may
    /// run long, the executor's cleanup also runs at once. False when the run had already
    /// ended.
    pub(super) async fn cancel_run(
        self: &Arc<Self>,
        row: &RunRow,
        by: &Actor,
    ) -> anyhow::Result<bool> {
        let reason = format!("cancelled by {}", by.label());
        let run_lock = self.run_locks.lock(&row.id).await;
        let ended = self
            .finish(row, Finish::Cancelled(reason), Settle::Outside)
            .await?;
        drop(run_lock);
        if !ended {
            return Ok(false);
        }
        if self.lane_active(&row.id) {
            let ctx = self.cleanup_context(row).await;
            if let Err(error) = self.executor.cancel(&ctx).await {
                tracing::warn!(run = %row.id, "cleaning up a cancelled run at once: {error:#}");
            }
        }
        self.wake(&row.id, Wake::Tick);
        Ok(true)
    }

    /// Ends a live run as cancelled from its own lane (its uncertain call's decision); the
    /// lane's finish runs the cleanup.
    pub(super) async fn cancel_in_lane(&self, row: &RunRow, by: &Actor) -> anyhow::Result<bool> {
        let reason = format!("cancelled by {}", by.label());
        let settle = Settle::Lane { unexecuted: None };
        self.finish(row, Finish::Cancelled(reason), settle).await
    }

    /// An ended run's pending cleanup, from its lane: no call of the run runs meanwhile. Its
    /// open reservations settle against the flow's live workers, read under the flow's
    /// capacity lock (a visible worker of the run binds one, else it is released); its open
    /// questions are withdrawn (a cancelled run's by the executor's cleanup, which also cancels
    /// its tasks); then the mark clears, at the generation read
    /// first. A failed step stays for the next try. Nothing pending: nothing to do.
    pub(super) async fn clean_up_in_lane(&self, row: &RunRow) -> anyhow::Result<()> {
        let id = row.id.clone();
        let Some(generation) = self.db(move |db| store::pending_cleanup(db, &id)).await? else {
            return Ok(());
        };
        let id = row.id.clone();
        let status = self.db(move |db| capacity::status(db, &id)).await?;
        if status.is_none_or(RunStatus::is_live) {
            return Ok(());
        }
        {
            let _capacity = self.flow_locks.lock(&flow_key(row)).await;
            let live = self.host.live_workers(&row.project, &row.flow).await;
            let (id, now) = (row.id.clone(), self.host.now_ms());
            self.db(move |db| capacity::reconcile(db, &id, &live, now))
                .await?;
        }
        let cleaned = if status == Some(RunStatus::Cancelled) {
            // Withdraws the run's questions too.
            let ctx = self.cleanup_context(row).await;
            self.executor.cancel(&ctx).await
        } else {
            self.host.withdraw_run(&row.id).await
        };
        if let Err(error) = cleaned {
            tracing::warn!(run = %row.id, "cleaning up an ended run, retrying later: {error:#}");
            let (id, now) = (row.id.clone(), self.host.now_ms());
            self.db(move |db| store::retry_cleanup(db, &id, now))
                .await?;
            return Ok(());
        }
        let id = row.id.clone();
        self.db(move |db| store::finish_cleanup(db, &id, generation))
            .await?;
        Ok(())
    }

    /// The context a cancelled run's cleanup acts in. The flow may be gone; cleanup then acts
    /// with no permissions beyond the run's own.
    pub(super) async fn cleanup_context(&self, row: &RunRow) -> RunContext {
        let (_, meta) = super::meta::split(&row.inputs);
        let grant = self
            .run_grant(row, &meta)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        context(row, grant, self.host.now_ms())
    }

    /// Retry or skip, in the run's lane: checks the run is uncertain, withdraws its decision,
    /// applies the action, answers the caller, then steps on.
    pub(super) async fn act_in_lane(
        self: &Arc<Self>,
        run: &str,
        act: Act,
        reply: oneshot::Sender<Result<(), ActError>>,
    ) {
        let prepared = self.prepare_act(run, act).await;
        let Prepared {
            row,
            mut ctx,
            entry,
            caps,
        } = match prepared {
            Ok(prepared) => prepared,
            Err(Refused::Answered(error)) => {
                drop(reply.send(Err(error)));
                // The Inbox's answer came first: apply it now.
                if let Err(error) = self.step(run, None).await {
                    tracing::warn!(
                        run,
                        "flow run step after an answered decision failed: {error:#}"
                    );
                }
                return;
            }
            Err(Refused::Other(error)) => {
                drop(reply.send(Err(error)));
                return;
            }
        };
        drop(reply.send(Ok(())));
        let stepped = match act {
            Act::Retry => match self.retry(&row, &mut ctx, &entry, caps, None).await {
                Ok(Resumed::Ready) => self.advance(&row, &mut ctx).await,
                Ok(Resumed::Stopped) => Ok(()),
                Err(error) => Err(error),
            },
            Act::Skip => self.advance(&row, &mut ctx).await,
        };
        if let Err(error) = stepped {
            tracing::warn!(run, "flow run step after {act:?} failed: {error:#}");
        }
    }

    async fn prepare_act(&self, run: &str, act: Act) -> Result<Prepared, Refused> {
        let row = self
            .load_live(run)
            .await?
            .ok_or_else(|| ActError::Conflict(format!("run {run} has already ended")))?;
        let id = row.id.clone();
        let (last, wait) = self
            .db(move |db| Ok((runs::last_entry(db, &id)?, runs::load_wait(db, &id)?)))
            .await?;
        let in_flight = last.filter(|entry| entry.state == JournalState::Started);
        let (Some(entry), RunStatus::Uncertain) = (in_flight, row.status) else {
            return Err(ActError::Conflict(format!(
                "run {run} has no uncertain call to retry or skip"
            ))
            .into());
        };
        // Read before anything changes: when it cannot be read, nothing did.
        let caps = match act {
            Act::Retry => self
                .retry_caps(&row, &entry.call)
                .await?
                .map_err(|unavailable| {
                    ActError::Unavailable(format!(
                        "the flow cannot be evaluated now: {unavailable}"
                    ))
                })?,
            Act::Skip => None,
        };
        if let Some(wait) = wait.filter(uncertain_wait)
            && let WaitSpec::Decision { decision } = &wait.spec
        {
            self.withdraw_uncertain(run, decision).await?;
        }
        let Some(mut ctx) = self.guard(&row).await? else {
            return Err(ActError::Conflict(format!("run {run} has ended")).into());
        };
        ctx.index = u32::try_from(entry.idx).unwrap_or(u32::MAX);
        match act {
            Act::Retry => self.reopen(&row, &ctx).await?,
            Act::Skip => self.skip(&row, &ctx, &entry).await?,
        }
        Ok(Prepared {
            row,
            ctx,
            entry,
            caps,
        })
    }

    /// Withdraws an uncertain call's decision before acting on the call directly. The
    /// withdrawal and an Inbox answer are one transition on the decision: an answer stored
    /// first wins and refuses the action. A withdrawal that fails refuses it too, before
    /// anything changed: the wait stays, and the decision may hold an answer.
    async fn withdraw_uncertain(&self, run: &str, decision: &str) -> Result<(), Refused> {
        let withdrew = self.host.withdraw(decision).await.map_err(|error| {
            tracing::warn!(
                run,
                decision,
                "withdrawing an uncertain call's decision: {error:#}"
            );
            ActError::Unavailable(format!(
                "the uncertain call's decision could not be withdrawn; try again: {error:#}"
            ))
        })?;
        if withdrew {
            return Ok(());
        }
        match self.host.decision(decision).await? {
            DecisionStatus::Answered { choice, .. } => Err(Refused::Answered(ActError::Conflict(
                format!("run {run}'s uncertain call was already answered: {choice}"),
            ))),
            DecisionStatus::Open | DecisionStatus::Closed => Ok(()),
        }
    }
}

/// A retry or skip ready to act in the lane.
struct Prepared {
    row: RunRow,
    ctx: RunContext,
    /// The uncertain call.
    entry: runs::JournalEntry,
    /// A retried spawn's worker limits.
    caps: Option<WorkerCaps>,
}

/// Why a retry or skip does not act.
enum Refused {
    /// The Inbox answered the uncertain call's decision first: the lane applies that answer.
    Answered(ActError),
    Other(ActError),
}

impl From<ActError> for Refused {
    fn from(error: ActError) -> Self {
        Refused::Other(error)
    }
}

impl From<anyhow::Error> for Refused {
    fn from(error: anyhow::Error) -> Self {
        Refused::Other(ActError::Internal(error))
    }
}

#[cfg(test)]
#[path = "actions_tests.rs"]
mod tests;
