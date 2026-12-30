//! The daemon effects behind every flow API call (SW-693): [`DaemonExecutor`] implements the
//! engine's [`Executor`] (`flows::exec`) over the application services the HTTP handlers use.
//!
//! - A call acts as the run (`ctx.actor`, labelled `flow:NAME#RUN`) in the run's project,
//!   bounded by `ctx.permissions`; a refusal is an error outcome naming the permission.
//! - Expected failures are values (`RebaseResult { ok: false }`), never errors.
//! - Board writes carry a token (run, journal index, edit) so a retried call applies once.
//! - Dry runs (`FlowMode::DryRun`) read for real, make each write's checks (`authorize`
//!   per namespace) and answer it with a placeholder (`dry`); a wait on a placeholder is
//!   satisfied at once.
//!
//! Namespaces: `board` (card.*), `tasks` (task.*, worker.*), `runs` (flows.start, run.*),
//! `agents` (agent.*), `worktrees` (worktree.*, checks.run), `host` (host.run, prompt),
//! `inbox` (ask.host, notify.host, through `application::inbox`), `waits` (wait_any, wait_all,
//! wait_event, sleep, and the re-check of every [`WaitSpec`]; `scans` keeps how far each
//! event wait has read). `args` decodes the journal's argument JSON, `refs` the `$ref`
//! values in it.

mod agents;
mod args;
mod board;
mod dry;
mod host;
mod inbox;
mod refs;
mod runs;
mod scans;
mod tasks;
mod waits;
mod worktrees;

pub(crate) use inbox::report_failed_run;
pub(crate) use waits::event_value;

use anyhow::{Result, anyhow, ensure};
use serde::Serialize;
use serde_json::Value as Json;

use super::api::call::Call;
use super::events::WorkspaceEvent;
use super::exec::{Checked, ChildRuns, Executed, Executor, RunContext};
use super::store::{FlowMode, Outcome, WaitSpec};
use crate::application::Application;
use crate::application::checks::Checks;
use crate::config::ProjectCfg;

/// The executor the engine drives. `runs` is the engine's side of child runs.
pub(crate) struct DaemonExecutor<R> {
    app: Application,
    runs: R,
    /// How far each parked event wait has scanned the outboxes.
    scans: scans::ScanPositions,
}

impl<R: ChildRuns> DaemonExecutor<R> {
    pub(crate) fn new(app: &Application, runs: R) -> Self {
        Self {
            app: app.clone(),
            runs,
            scans: scans::ScanPositions::default(),
        }
    }

    /// Each namespace's future is boxed: together they would make every call's future as
    /// large as the largest (a command's output buffers, a landing).
    async fn dispatch(&self, ctx: &RunContext, call: &Call) -> Result<Executed> {
        let app = &self.app;
        let namespace = call.name.split('.').next().unwrap_or_default();
        match namespace {
            "card" => Box::pin(board::execute(app, ctx, call)).await,
            "task" | "worker" => Box::pin(tasks::execute(app, ctx, call)).await,
            "flows" | "run" => Box::pin(runs::execute(&self.runs, ctx, call)).await,
            "agent" => Box::pin(agents::execute(app, ctx, call)).await,
            "worktree" | "checks" => Box::pin(worktrees::execute(app, ctx, call)).await,
            "host" | "prompt" => Box::pin(host::execute(app, ctx, call)).await,
            "ask" | "notify" => Box::pin(inbox::execute(app, ctx, call)).await,
            "wait_any" | "wait_all" | "wait_event" | "sleep" => {
                Box::pin(waits::execute(app, &self.runs, ctx, call)).await
            }
            _ => Err(anyhow!("unknown call {}", call.name)),
        }
    }
}

impl<R: ChildRuns> Executor for DaemonExecutor<R> {
    async fn execute(&self, ctx: &RunContext, call: &Call) -> Executed {
        let result = match (ctx.mode, effect(&call.name)) {
            (_, None) => Err(anyhow!("unknown call {}", call.name)),
            (FlowMode::DryRun, Some(Effect::Board | Effect::Write)) => {
                Box::pin(dry::execute(&self.app, ctx, call)).await
            }
            _ => self.dispatch(ctx, call).await,
        };
        result.unwrap_or_else(|error| Executed::Done(Outcome::Error(format!("{error:#}"))))
    }

    /// The waiting call shapes the result: a task wait answers a `Task` for `task.send`,
    /// `task.followup` and `task.wait`, a `Worker` for `worker.spawn(wait=True)` and the
    /// fields for `worker.result`; a run wait a `RunOutcome` or the run's value; a group its
    /// members in the call's order.
    async fn check(
        &self,
        ctx: &RunContext,
        call: &Call,
        spec: &WaitSpec,
        event: Option<&WorkspaceEvent>,
    ) -> Checked {
        let checking = waits::check(&self.app, &self.runs, &self.scans, ctx, call, spec, event);
        reached(ctx, call, Box::pin(checking).await)
    }

    async fn expire(&self, ctx: &RunContext, call: &Call, spec: &WaitSpec, error: &str) -> Checked {
        let expiring = waits::expire(&self.app, &self.runs, ctx, call, spec, error);
        reached(ctx, call, Box::pin(expiring).await)
    }

    fn repeatable(&self, call: &Call) -> bool {
        matches!(
            effect(&call.name),
            Some(Effect::Read | Effect::Board | Effect::Wait)
        )
    }

    /// A check has one slot on the host, so one nobody waits for would hold up every other.
    /// Tasks and child runs go on: they are work of their own.
    async fn timed_out(&self, spec: &WaitSpec) {
        if let WaitSpec::Check { runs } = spec {
            crate::application::finish_gate::cancel_runs(&self.app, runs).await;
        }
    }

    async fn cancel(&self, ctx: &RunContext) -> Result<()> {
        // Every part runs even when one fails, so a cancelled run leaves as little open as
        // it can; the first error is reported.
        self.scans.forget_run(&ctx.run);
        // By who started them, not by the parked wait: the cancel may come while `checks.run`
        // is still queueing them.
        Checks::new(&self.app).cancel_started_by(&ctx.actor).await;
        let decisions = inbox::withdraw_for_run(&self.app, ctx).await;
        let tasks = tasks::cancel_sent(&self.app, ctx).await;
        decisions.and(tasks)
    }
}

/// A read of a wait. Definitive answers (a task or decision gone, a member that failed, a
/// refused scope) come as `Ready(Error)`. An `Err` failed to reach the state (a busy database,
/// a read): the wait stays parked and the next check retries.
fn reached(ctx: &RunContext, call: &Call, checked: Result<Checked>) -> Checked {
    checked.unwrap_or_else(|error| {
        tracing::warn!(
            run = %ctx.run,
            index = ctx.index,
            call = %call.name,
            "re-checking a flow wait failed; it stays parked: {error:#}"
        );
        Checked::Unavailable
    })
}

/// What a call does to the workspace, which decides dry runs and crash retries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Effect {
    /// Reads state: executes in dry runs, retried after a crash.
    Read,
    /// A board edit with a write token: placeholder in dry runs, retried after a crash.
    Board,
    /// Any other effect: placeholder in dry runs; a crash mid-call makes the run uncertain.
    Write,
    /// Parks on state without changing it (or answers at once): repeatable.
    Wait,
}

/// The dispatch table: what each journal call may do, and so whether it is repeatable
/// (`notes/flows-engine.md`, "Uncertain calls").
fn effect(name: &str) -> Option<Effect> {
    Some(match name {
        "card.get" | "task.get" | "agent.get" | "agent.attached" | "worktree.get" | "prompt" => {
            Effect::Read
        }
        "card.create" | "card.update" | "card.comment" | "card.check_add" | "card.link" => {
            Effect::Board
        }
        // A repeated cancel finds the task cancelled and changes nothing.
        "task.cancel" => Effect::Board,
        "task.send" | "task.followup" | "worker.spawn" | "flows.start" | "agent.prompt"
        | "agent.stop" | "worktree.create" | "worktree.rebase" | "worktree.land"
        | "worktree.remove" | "checks.run" | "ask.host" | "notify.host" | "host.run" => {
            Effect::Write
        }
        "card.wait_column" | "task.wait" | "worker.result" | "run.wait" | "run.result"
        | "wait_any" | "wait_all" | "wait_event" | "sleep" => Effect::Wait,
        _ => return None,
    })
}

// ── Shared helpers ─────────────────────────────────────────────────────

/// A finished call's value: a typed record (`"$type"`-tagged) or plain JSON.
fn done(value: impl Serialize) -> Result<Executed> {
    Ok(Executed::Done(Outcome::Value(serde_json::to_value(value)?)))
}

/// A finished call without a value (`None` in the script).
fn nothing() -> Result<Executed> {
    Ok(Executed::Done(Outcome::Value(Json::Null)))
}

/// Refuses unless `granted`, naming the permission the flow's limits do not give.
fn require(granted: bool, permission: &str) -> Result<()> {
    ensure!(
        granted,
        "the run may not do this: its permissions lack `{permission}`"
    );
    Ok(())
}

/// The run's project as the configuration holds it now.
async fn project(app: &Application, ctx: &RunContext) -> Result<ProjectCfg> {
    let config = app.config_authority.read_config().await;
    config
        .projects
        .iter()
        .find(|project| project.id == ctx.project)
        .cloned()
        .ok_or_else(|| anyhow!("the run's project {} no longer exists", ctx.project))
}

/// The deadline of a call's `timeout` (`"30m"`, Timers' duration syntax), if it has one.
fn deadline(ctx: &RunContext, timeout: Option<&str>) -> Result<Option<u64>> {
    let Some(timeout) = timeout else {
        return Ok(None);
    };
    let seconds = crate::config::timer_trigger::duration(timeout)
        .map_err(|error| anyhow!("duration {timeout:?}: {error:#}"))?;
    Ok(Some(
        ctx.now_ms.saturating_add(seconds.saturating_mul(1000)),
    ))
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
