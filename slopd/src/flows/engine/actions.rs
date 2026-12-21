//! What the user (or a permitted agent) does to a run: cancel, retry or skip an uncertain call,
//! reassign fix tasks to another agent. The routes and an uncertain call's decision both end
//! here.
//!
//! - **Cancel** ends the run at once, outside its lane: a call executing meanwhile finds the
//!   run ended when it records (`step`), and the executor's cleanup runs again there for what
//!   that call opened. The executor withdraws the run's decisions and cancels open tasks it
//!   sent; agents and worktrees it created stay.
//! - **Retry** and **skip** apply only to an uncertain call and run in the run's lane, so they
//!   never interleave with a step; the uncertain decision is withdrawn first.
//! - **Reassign** sets the agent override the next calls read.

use std::sync::Arc;

use serde_json::Value as Json;
use tokio::sync::oneshot;

use super::runs::{self, Finish, RunRow};
use super::service::{Engine, Wake};
use super::step::{Resumed, context, uncertain_wait};
use crate::flows::events::Actor;
use crate::flows::exec::Executor;
use crate::flows::store::{JournalState, RunStatus, WaitSpec};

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
    /// Applies `action` to `run` for `by`; returns the run as it stands after.
    pub(crate) async fn act(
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

    async fn load(&self, run: &str) -> anyhow::Result<Option<RunRow>> {
        let id = run.to_owned();
        self.db(move |db| runs::load_run(db, &id)).await
    }

    /// Ends a live run as cancelled and cleans up through the executor. False when the run
    /// had already ended.
    pub(super) async fn cancel_run(&self, row: &RunRow, by: &Actor) -> anyhow::Result<bool> {
        let reason = format!("cancelled by {}", by.label());
        if !self.finish(row, Finish::Cancelled(reason)).await? {
            return Ok(false);
        }
        let now = self.host.now_ms();
        // The owner may be gone; cleanup then acts with no permissions beyond the run's own.
        let grant = self
            .host
            .grant(&row.project, &row.flow)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        let ctx = context(row, grant, now);
        if let Err(error) = self.executor.cancel(&ctx).await {
            tracing::warn!(run = %row.id, "cleaning up a cancelled run: {error:#}");
        }
        Ok(true)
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
        let (row, mut ctx, idx, call) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                drop(reply.send(Err(error)));
                return;
            }
        };
        drop(reply.send(Ok(())));
        let stepped = match act {
            Act::Retry => match self.execute_call(&row, &mut ctx, idx, &call).await {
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

    async fn prepare_act(
        &self,
        run: &str,
        act: Act,
    ) -> Result<
        (
            RunRow,
            crate::flows::exec::RunContext,
            usize,
            crate::flows::api::call::Call,
        ),
        ActError,
    > {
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
            )));
        };
        if let Some(wait) = wait.filter(uncertain_wait)
            && let WaitSpec::Decision { decision } = &wait.spec
            && let Err(error) = self.host.withdraw(decision).await
        {
            tracing::warn!(
                run,
                decision,
                "withdrawing an uncertain call's decision: {error:#}"
            );
        }
        let Some(mut ctx) = self.guard(&row).await? else {
            return Err(ActError::Conflict(format!("run {run} has ended")));
        };
        ctx.index = u32::try_from(entry.idx).unwrap_or(u32::MAX);
        match act {
            Act::Retry => self.reopen(&row, &ctx).await?,
            Act::Skip => self.skip(&row, &ctx, entry.idx).await?,
        }
        Ok((row, ctx, entry.idx, entry.call))
    }
}

#[cfg(test)]
#[path = "actions_tests.rs"]
mod tests;
