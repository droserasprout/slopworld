//! The daemon effects behind every flow API call (SW-693): [`DaemonExecutor`] implements the
//! engine's [`Executor`] (`flows::exec`) over the application services the HTTP handlers use.
//!
//! - A call acts as the run (`ctx.actor`, labelled `flow:NAME#RUN`) in the run's project,
//!   bounded by `ctx.permissions`; a refusal is an error outcome naming the permission.
//! - Expected failures are values (`RebaseResult { ok: false }`), never errors.
//! - Board writes carry a token (run, journal index, edit) so a retried call applies once.
//! - Dry runs (`FlowMode::DryRun`) read for real and answer writes with placeholders
//!   (`dry`); a wait on a placeholder is satisfied at once.
//!
//! Namespaces: `board` (card.*), `tasks` (task.*, worker.*), `runs` (flows.start, run.*),
//! `agents` (agent.*), `worktrees` (worktree.*, checks.run), `host` (host.run, prompt),
//! `inbox` (ask.host, notify.host; the Inbox itself is M4's), `waits` (wait_any, wait_all,
//! wait_event, sleep, and the re-check of every [`WaitSpec`]). `args` decodes the journal's
//! argument JSON, `refs` the `$ref` values in it.

mod agents;
mod args;
mod board;
mod dry;
mod host;
pub(crate) mod inbox;
mod refs;
mod runs;
mod tasks;
mod waits;
mod worktrees;

use anyhow::{Result, anyhow, ensure};
use serde::Serialize;
use serde_json::Value as Json;

use super::api::call::Call;
use super::events::WorkspaceEvent;
use super::exec::{Checked, ChildRuns, Executed, Executor, RunContext};
use super::store::{FlowMode, Outcome, WaitSpec};
use crate::application::Application;
use crate::config::ProjectCfg;
pub(crate) use inbox::Inbox;

/// The executor the engine drives. `runs` is the engine's side of child runs; `inbox` asks
/// and notifies the user (M4's Inbox, behind [`Inbox`] until it lands).
pub(crate) struct DaemonExecutor<R, I> {
    app: Application,
    runs: R,
    inbox: I,
}

impl<R: ChildRuns, I: Inbox> DaemonExecutor<R, I> {
    pub(crate) fn new(app: &Application, runs: R, inbox: I) -> Self {
        Self {
            app: app.clone(),
            runs,
            inbox,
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
            "ask" | "notify" => Box::pin(inbox::execute(&self.inbox, ctx, call)).await,
            "wait_any" | "wait_all" | "wait_event" | "sleep" => {
                Box::pin(waits::execute(app, &self.runs, ctx, call)).await
            }
            _ => Err(anyhow!("unknown call {}", call.name)),
        }
    }

    /// [`Executor::check`] knowing the waiting call, which shapes the result: a task wait
    /// answers a `Task` for `task.send`, `task.followup` and `task.wait`, a `Worker` for
    /// `worker.spawn(wait=True)` and the task's fields for `worker.result`. The trait's
    /// `check` has no call and answers the `Task` shape (reported as a contract gap).
    pub(crate) async fn check_call(
        &self,
        ctx: &RunContext,
        call: Option<&Call>,
        spec: &WaitSpec,
        event: Option<&WorkspaceEvent>,
    ) -> Checked {
        let checking = waits::check(&self.app, &self.runs, &self.inbox, ctx, call, spec, event);
        match Box::pin(checking).await {
            Ok(checked) => checked,
            Err(error) => Checked::Ready(Outcome::Error(format!("{error:#}"))),
        }
    }
}

impl<R: ChildRuns, I: Inbox> Executor for DaemonExecutor<R, I> {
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

    async fn check(
        &self,
        ctx: &RunContext,
        spec: &WaitSpec,
        event: Option<&WorkspaceEvent>,
    ) -> Checked {
        self.check_call(ctx, None, spec, event).await
    }

    fn repeatable(&self, call: &Call) -> bool {
        matches!(
            effect(&call.name),
            Some(Effect::Read | Effect::Board | Effect::Wait)
        )
    }

    async fn cancel(&self, ctx: &RunContext) -> Result<()> {
        // Both halves run even when one fails, so a cancelled run leaves as little open as
        // it can; the first error is reported.
        let decisions = self.inbox.withdraw_for_run(&ctx.run).await;
        let tasks = tasks::cancel_sent(&self.app, ctx).await;
        decisions.and(tasks)
    }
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

/// The dispatch table (`flows-contracts.md`, "Journal call names").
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

/// Refuses unless `granted`, naming the permission the run's owner (or the flow's limits)
/// does not give.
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
