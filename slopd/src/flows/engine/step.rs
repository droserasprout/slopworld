//! One step of a run: from its rows to its next resting point (a wait, an uncertain call, its
//! end). Stages:
//!
//! 1. **Guards**: wall time, then the flow's grant (deleted flow or departed owner fail the
//!    run); the grant becomes the [`RunContext`].
//! 2. **Resume**: a call left `started` is either parked (its wait is re-checked, or timed
//!    out past its deadline), uncertain (its decision is read back), or was cut off by a
//!    crash (repeatable calls and dry runs re-execute; others make the run uncertain).
//! 3. **Advance**: evaluate against the journal; `Next(call)` is journaled `started`,
//!    executed, then recorded or parked; `Done` and `Failed` finish the run. Repeats until the
//!    run parks or ends.
//!
//! Every write checks the run is still live in the same statement (`runs`), so a run
//! cancelled while a call executes simply stops here.

use std::sync::Arc;

use anyhow::Result;
use serde_json::{Value as Json, json};

use super::DEFAULT_WALL_TIME;
use super::evaluate::Step;
use super::host::{DecisionStatus, UncertainAsk};
use super::meta::{self, RunMeta};
use super::runs::{self, Counter, Finish, JournalEntry, RunRow, Wait};
use super::service::Engine;
use crate::flows::api::call::Call;
use crate::flows::events::{Actor, EventKind, WorkspaceEvent};
use crate::flows::exec::{Checked, Executed, Executor, RunContext};
use crate::flows::store::{FlowMode, JournalState, Outcome, RunStatus, WaitSpec};

/// The `effect` of an uncertain call's decision wait, which tells it from a call's own wait.
const UNCERTAIN_EFFECT: &str = "uncertain";

/// Where resuming a run's in-flight call left it.
pub(super) enum Resumed {
    /// Nothing in flight (any more): evaluate.
    Ready,
    /// Still parked, uncertain, or ended: stop here.
    Stopped,
}

impl<X: Executor + 'static> Engine<X> {
    /// Steps `run` once; `event` is the workspace event that woke it, if any.
    pub(super) async fn step(
        self: &Arc<Self>,
        run: &str,
        event: Option<&WorkspaceEvent>,
    ) -> Result<()> {
        let Some(row) = self.load_live(run).await? else {
            return Ok(());
        };
        let Some(mut ctx) = self.guard(&row).await? else {
            return Ok(());
        };
        match self.resume_call(&row, &mut ctx, event).await? {
            Resumed::Ready => self.advance(&row, &mut ctx).await,
            Resumed::Stopped => Ok(()),
        }
    }

    /// The run's row while it is live.
    pub(super) async fn load_live(&self, run: &str) -> Result<Option<RunRow>> {
        let id = run.to_owned();
        let row = self.db(move |db| runs::load_run(db, &id)).await?;
        Ok(row.filter(|row| row.status.is_live()))
    }

    // ── Guards ──

    /// Fails the run past its wall time or when its flow or owner is gone; otherwise its
    /// context for this step. A grant that could not be read is an `Err` and a retry.
    pub(super) async fn guard(&self, row: &RunRow) -> Result<Option<RunContext>> {
        let now = self.host.now_ms();
        let (_, meta) = meta::split(&row.inputs);
        if now >= wall_deadline(row, &meta) {
            self.fail_parked(row, "the run exceeded its wall time")
                .await?;
            return Ok(None);
        }
        match self.host.grant(&row.project, &row.flow).await {
            Ok(Ok(grant)) => Ok(Some(context(row, grant, now))),
            Ok(Err(gone)) => {
                self.fail_parked(row, &gone.message()).await?;
                Ok(None)
            }
            // A failed read is no verdict: the run steps again later.
            Err(error) => {
                self.retry_later(&row.id);
                Err(error.context("reading the flow's grant"))
            }
        }
    }

    /// Fails a run from outside its flow (a guard): its open decisions go with it.
    async fn fail_parked(&self, row: &RunRow, message: &str) -> Result<()> {
        self.finish(row, Finish::Failed(message.to_owned())).await?;
        Ok(())
    }

    // ── Resume ──

    async fn resume_call(
        self: &Arc<Self>,
        row: &RunRow,
        ctx: &mut RunContext,
        event: Option<&WorkspaceEvent>,
    ) -> Result<Resumed> {
        let id = row.id.clone();
        let (last, wait) = self
            .db(move |db| Ok((runs::last_entry(db, &id)?, runs::load_wait(db, &id)?)))
            .await?;
        let Some(last) = last.filter(|entry| entry.state == JournalState::Started) else {
            // Nothing in flight: a wait or status left over from a crash between the
            // outcome and its cleanup is cleared here.
            if wait.is_some() || row.status != RunStatus::Running {
                self.set_running(row, wait.is_some()).await?;
            }
            return Ok(Resumed::Ready);
        };
        ctx.index = u32::try_from(last.idx).unwrap_or(u32::MAX);
        match wait.filter(|wait| wait.idx == last.idx) {
            Some(wait) if is_uncertain(&wait) => {
                self.resolve_uncertain(row, ctx, &last, &wait).await
            }
            Some(wait) => self.recheck(row, ctx, &last, &wait, event).await,
            None if row.status == RunStatus::Uncertain => {
                // Uncertain, but its decision was never parked (a crash in between).
                self.make_uncertain(row, ctx, &last).await?;
                Ok(Resumed::Stopped)
            }
            None if row.mode == FlowMode::DryRun || self.executor.repeatable(&last.call) => {
                // Cut off mid-call; safe to run again.
                self.execute_call(row, ctx, last.idx, &last.call).await
            }
            None => {
                self.make_uncertain(row, ctx, &last).await?;
                Ok(Resumed::Stopped)
            }
        }
    }

    /// Re-checks a parked wait: past its deadline it ends (`timeout after D`, or `None` for a
    /// sleep); otherwise the executor reads the state, with the waking event when there is one.
    async fn recheck(
        &self,
        row: &RunRow,
        ctx: &RunContext,
        entry: &JournalEntry,
        wait: &Wait,
        event: Option<&WorkspaceEvent>,
    ) -> Result<Resumed> {
        let outcome = match wait.deadline_ms {
            Some(deadline) if ctx.now_ms >= deadline => match &wait.spec {
                WaitSpec::Sleep => Outcome::Value(Json::Null),
                WaitSpec::Decision { decision } => {
                    // The run moves on without the answer: the question goes with it.
                    self.host.withdraw(decision).await?;
                    Outcome::Error(timeout_message(&entry.call, wait))
                }
                _ => Outcome::Error(timeout_message(&entry.call, wait)),
            },
            _ => match self
                .executor
                .check(ctx, &entry.call, &wait.spec, event)
                .await
            {
                Checked::Pending => return Ok(Resumed::Stopped),
                Checked::Ready(outcome) => outcome,
            },
        };
        let (id, idx, now) = (row.id.clone(), entry.idx, ctx.now_ms);
        let recorded = self
            .db(move |db| {
                runs::record_finished(db, &id, idx, &outcome, now)?;
                runs::clear_wait(db, &id)?;
                runs::set_status(db, &id, RunStatus::Running, now)
            })
            .await;
        if self.stopped_by_cancel(row, ctx, recorded).await? {
            return Ok(Resumed::Stopped);
        }
        self.changed(vec![row.id.clone()]);
        Ok(Resumed::Ready)
    }

    // ── Uncertain calls ──

    /// Asks the user about a call that may or may not have happened and parks the run on the
    /// answer. The status goes first, so a crash before the decision is parked comes back
    /// here; the open decision an earlier ask raised is then reused, not asked again. A run
    /// that ended meanwhile (a cancel outside the lane) withdraws the decision it just raised.
    pub(super) async fn make_uncertain(
        &self,
        row: &RunRow,
        ctx: &RunContext,
        entry: &JournalEntry,
    ) -> Result<()> {
        let (id, now) = (row.id.clone(), ctx.now_ms);
        self.db(move |db| runs::set_status(db, &id, RunStatus::Uncertain, now))
            .await?;
        self.changed(vec![row.id.clone()]);
        let asked = self.host.open_uncertain(&row.id, entry.idx).await?;
        let decision = match asked {
            Some(decision) => decision,
            None => self.ask_uncertain(row, entry).await?,
        };
        let (id, idx) = (row.id.clone(), entry.idx);
        let wait = Wait {
            idx,
            spec: WaitSpec::Decision {
                decision: decision.clone(),
            },
            effect: json!(UNCERTAIN_EFFECT),
            deadline_ms: None,
            since_ms: now,
        };
        if let Err(error) = self.db(move |db| runs::park_wait(db, &id, &wait)).await {
            // Ended meanwhile (a cancel outside the lane): its decision must not stay open.
            if self.load_live(&row.id).await?.is_none() {
                self.host.withdraw(&decision).await?;
                return Ok(());
            }
            return Err(error);
        }
        self.changed(vec![row.id.clone()]);
        Ok(())
    }

    async fn ask_uncertain(&self, row: &RunRow, entry: &JournalEntry) -> Result<String> {
        let line = entry
            .line
            .map(|line| format!(", line {line}"))
            .unwrap_or_default();
        self.host
            .ask(UncertainAsk {
                project: row.project.clone(),
                run: row.id.clone(),
                flow: row.flow.clone(),
                idx: entry.idx,
                title: format!("{} may or may not have happened", entry.call.name),
                body: format!(
                    "Run `{}` of flow `{}` stopped while `{}` (call {}{line}) was running, so \
                     its effect may or may not have happened.\n\n- **Retry** runs it again.\n\
                     - **Skip** goes on as if it failed (\"skipped by the user\").\n\
                     - **Cancel** ends the run.",
                    row.id, row.flow, entry.call.name, entry.idx
                ),
            })
            .await
    }

    /// Reads an uncertain call's decision back and applies the answer.
    async fn resolve_uncertain(
        self: &Arc<Self>,
        row: &RunRow,
        ctx: &mut RunContext,
        entry: &JournalEntry,
        wait: &Wait,
    ) -> Result<Resumed> {
        let WaitSpec::Decision { decision } = &wait.spec else {
            return Ok(Resumed::Stopped);
        };
        match self.host.decision(decision).await? {
            DecisionStatus::Open => Ok(Resumed::Stopped),
            DecisionStatus::Answered(choice) => match choice.as_str() {
                "retry" => {
                    self.reopen(row, ctx).await?;
                    self.execute_call(row, ctx, entry.idx, &entry.call).await
                }
                "skip" => {
                    self.skip(row, ctx, entry.idx).await?;
                    Ok(Resumed::Ready)
                }
                "cancel" => {
                    self.cancel_run(row, &Actor::Host).await?;
                    Ok(Resumed::Stopped)
                }
                other => {
                    tracing::warn!(run = %row.id, choice = other, "unknown answer to an uncertain call; asking again");
                    self.make_uncertain(row, ctx, entry).await?;
                    Ok(Resumed::Stopped)
                }
            },
            // Withdrawn or expired while the run is still live: ask again.
            DecisionStatus::Closed => {
                self.make_uncertain(row, ctx, entry).await?;
                Ok(Resumed::Stopped)
            }
        }
    }

    /// Back to `running` with the uncertain call still in flight, for a retry.
    pub(super) async fn reopen(&self, row: &RunRow, ctx: &RunContext) -> Result<()> {
        let (id, now) = (row.id.clone(), ctx.now_ms);
        self.db(move |db| {
            runs::clear_wait(db, &id)?;
            runs::set_status(db, &id, RunStatus::Running, now)
        })
        .await?;
        self.changed(vec![row.id.clone()]);
        Ok(())
    }

    /// Records the uncertain call as skipped (replay raises "skipped by the user" there).
    pub(super) async fn skip(&self, row: &RunRow, ctx: &RunContext, idx: usize) -> Result<()> {
        let (id, now) = (row.id.clone(), ctx.now_ms);
        self.db(move |db| {
            runs::record_skipped(db, &id, idx, now)?;
            runs::clear_wait(db, &id)?;
            runs::set_status(db, &id, RunStatus::Running, now)
        })
        .await?;
        self.changed(vec![row.id.clone()]);
        Ok(())
    }

    async fn set_running(&self, row: &RunRow, clear_wait: bool) -> Result<()> {
        let (id, now) = (row.id.clone(), self.host.now_ms());
        self.db(move |db| {
            if clear_wait {
                runs::clear_wait(db, &id)?;
            }
            runs::set_status(db, &id, RunStatus::Running, now)
        })
        .await?;
        self.changed(vec![row.id.clone()]);
        Ok(())
    }

    // ── Advance ──

    /// Evaluates and executes until the run parks or ends.
    pub(super) async fn advance(
        self: &Arc<Self>,
        row: &RunRow,
        ctx: &mut RunContext,
    ) -> Result<()> {
        let pinned = row.clone();
        let (entry, sources) = self.db(move |db| runs::run_sources(db, &pinned)).await?;
        let (inputs, meta) = meta::split(&row.inputs);
        loop {
            let id = row.id.clone();
            let (journal, logged) = self
                .db(move |db| Ok((runs::load_journal(db, &id)?, runs::log_len(db, &id)?)))
                .await?;
            let evaluation = match self
                .evaluate(&sources, &entry, &inputs, meta.event.as_ref(), &journal)
                .await
            {
                Ok(evaluation) => evaluation,
                Err(unavailable) => {
                    tracing::info!(run = %row.id, "flow evaluation unavailable, retrying: {unavailable}");
                    self.retry_later(&row.id);
                    return Ok(());
                }
            };
            ctx.now_ms = self.host.now_ms();
            // Replayed prefixes print again; only lines past what the log holds are new.
            let lines = evaluation.log.get(logged..).unwrap_or_default().to_vec();
            let (id, now) = (row.id.clone(), ctx.now_ms);
            let counted = self
                .db(move |db| {
                    runs::count_evaluation(db, &id, now)?;
                    runs::append_log(db, &id, &lines, now)
                })
                .await;
            if self.stopped_by_cancel(row, ctx, counted).await? {
                return Ok(());
            }
            let call = match evaluation.step {
                Step::Done(value) => {
                    self.finish(row, Finish::Done(value)).await?;
                    return Ok(());
                }
                Step::Failed { message, line } => {
                    let message = match line {
                        Some(line) => format!("line {line}: {message}"),
                        None => message,
                    };
                    self.finish(row, Finish::Failed(message)).await?;
                    return Ok(());
                }
                Step::Next(call) => call,
            };
            let idx = journal.len();
            ctx.index = u32::try_from(idx).unwrap_or(u32::MAX);
            let refusal = self
                .refusal(row, evaluation.declaration.as_ref(), &call, ctx.now_ms)
                .await?;
            let (id, line, started) = (row.id.clone(), evaluation.line, call.clone());
            let recorded = self
                .db(move |db| runs::record_started(db, &id, idx, &started, line, now))
                .await;
            if self.stopped_by_cancel(row, ctx, recorded).await? {
                return Ok(());
            }
            self.changed(vec![row.id.clone()]);
            if let Some(refusal) = refusal {
                // The engine's own refusal is the call's error: the script raises it there.
                let (id, outcome) = (row.id.clone(), Outcome::Error(refusal));
                let recorded = self
                    .db(move |db| runs::record_finished(db, &id, idx, &outcome, now))
                    .await;
                if self.stopped_by_cancel(row, ctx, recorded).await? {
                    return Ok(());
                }
                continue;
            }
            match self.execute_call(row, ctx, idx, &call).await? {
                Resumed::Ready => {}
                Resumed::Stopped => return Ok(()),
            }
        }
    }

    /// Why the engine refuses a call before executing it: the flow's worker limits.
    async fn refusal(
        &self,
        row: &RunRow,
        declaration: Option<&crate::flows::api::decl::FlowDecl>,
        call: &Call,
        now: u64,
    ) -> Result<Option<String>> {
        if call.name != "worker.spawn" || row.mode == FlowMode::DryRun {
            return Ok(None);
        }
        let Some(limits) = declaration.map(|declaration| &declaration.limits) else {
            return Ok(None);
        };
        if let Some(cap) = limits.workers_per_day {
            let (project, flow) = (row.project.clone(), row.flow.clone());
            let since = now.saturating_sub(24 * 3_600_000);
            let spawned = self
                .db(move |db| runs::count_starts(db, &project, &flow, Counter::Worker, since))
                .await?;
            if spawned >= u64::from(cap) {
                return Ok(Some(format!(
                    "the flow spawned {spawned} workers in the last day; limits(workers_per_day={cap})"
                )));
            }
        }
        if let Some(cap) = limits.live_workers {
            let live = self.host.live_workers(&row.project, &row.flow).await;
            if live >= cap {
                return Ok(Some(format!(
                    "the flow has {live} live workers; limits(live_workers={cap})"
                )));
            }
        }
        Ok(None)
    }

    /// Executes the call journaled `started` at `idx` and records its outcome or parks its
    /// wait.
    pub(super) async fn execute_call(
        &self,
        row: &RunRow,
        ctx: &mut RunContext,
        idx: usize,
        call: &Call,
    ) -> Result<Resumed> {
        ctx.index = u32::try_from(idx).unwrap_or(u32::MAX);
        let executed = self.executor.execute(ctx, call).await;
        let now = self.host.now_ms();
        ctx.now_ms = now;
        let worker = call.name == "worker.spawn" && row.mode != FlowMode::DryRun;
        let (id, project, flow) = (row.id.clone(), row.project.clone(), row.flow.clone());
        match executed {
            Executed::Done(outcome) => {
                let spawned = worker && matches!(outcome, Outcome::Value(_));
                let recorded = self
                    .db(move |db| {
                        runs::record_finished(db, &id, idx, &outcome, now)?;
                        if spawned {
                            runs::record_start(db, &project, &flow, Counter::Worker, now)?;
                        }
                        Ok(())
                    })
                    .await;
                if self.stopped_by_cancel(row, ctx, recorded).await? {
                    return Ok(Resumed::Stopped);
                }
                self.changed(vec![row.id.clone()]);
                Ok(Resumed::Ready)
            }
            Executed::Wait {
                spec,
                deadline_ms,
                effect,
            } => {
                let status = match spec {
                    WaitSpec::Decision { .. } => RunStatus::NeedsYou,
                    _ => RunStatus::Waiting,
                };
                let wait = Wait {
                    idx,
                    spec,
                    effect,
                    deadline_ms,
                    since_ms: now,
                };
                let parked = self
                    .db(move |db| {
                        runs::park_wait(db, &id, &wait)?;
                        runs::set_status(db, &id, status, now)?;
                        if worker {
                            runs::record_start(db, &project, &flow, Counter::Worker, now)?;
                        }
                        Ok(())
                    })
                    .await;
                if self.stopped_by_cancel(row, ctx, parked).await? {
                    return Ok(Resumed::Stopped);
                }
                self.changed(vec![row.id.clone()]);
                Ok(Resumed::Stopped)
            }
        }
    }

    /// After a write failed: whether the run had been ended meanwhile (cancelled while a call
    /// ran, or finished by a guard). The run's decisions are withdrawn again and a cancelled
    /// run's executor cleanup runs again, for what the call just opened. Any other failure is
    /// returned.
    async fn stopped_by_cancel(
        &self,
        row: &RunRow,
        ctx: &RunContext,
        written: Result<()>,
    ) -> Result<bool> {
        let Err(error) = written else {
            return Ok(false);
        };
        let id = row.id.clone();
        let now = self.db(move |db| runs::load_run(db, &id)).await?;
        match now.map(|now| now.status) {
            Some(status) if !status.is_live() => {
                // A decision the call just opened (ask.host) outlived the run's own cleanup.
                self.host.withdraw_run(&row.id).await;
                if status == RunStatus::Cancelled
                    && let Err(error) = self.executor.cancel(ctx).await
                {
                    tracing::warn!(run = %ctx.run, flow = %ctx.flow, "cleaning up after a cancelled run: {error:#}");
                }
                Ok(true)
            }
            _ => Err(error),
        }
    }

    // ── Endings ──

    /// Ends a live run, journals `run.finished` and pushes. False when it had already ended.
    pub(super) async fn finish(&self, row: &RunRow, finish: Finish) -> Result<bool> {
        let status = match &finish {
            Finish::Done(_) => RunStatus::Done,
            Finish::Failed(_) => RunStatus::Failed,
            Finish::Cancelled(_) => RunStatus::Cancelled,
        };
        let (id, now) = (row.id.clone(), self.host.now_ms());
        let ended = self
            .db(move |db| match runs::finish_run(db, &id, &finish, now) {
                Ok(()) => Ok(true),
                Err(error) => match runs::load_run(db, &id)? {
                    Some(run) if !run.status.is_live() => Ok(false),
                    _ => Err(error),
                },
            })
            .await?;
        if !ended {
            return Ok(false);
        }
        // Whatever ended it, no question of the run stays open.
        self.host.withdraw_run(&row.id).await;
        self.host
            .record_event(crate::application::flow_events::event(
                row.project.clone(),
                Actor::Run {
                    flow: row.flow.clone(),
                    run: row.id.clone(),
                },
                EventKind::RunFinished {
                    run: row.id.clone(),
                    flow: row.flow.clone(),
                    status: status.as_str().to_owned(),
                },
            ))
            .await;
        self.changed(vec![row.id.clone()]);
        Ok(true)
    }

    /// Fails a run whose row does not decode (found at resume).
    pub(super) async fn fail_broken(&self, run: &str, message: &str) -> Result<()> {
        let (id, now, finish) = (
            run.to_owned(),
            self.host.now_ms(),
            Finish::Failed(message.to_owned()),
        );
        self.db(move |db| runs::finish_run(db, &id, &finish, now))
            .await?;
        self.host.withdraw_run(run).await;
        self.changed(vec![run.to_owned()]);
        Ok(())
    }
}

/// The context a run's calls execute in now.
pub(super) fn context(row: &RunRow, grant: super::host::Grant, now: u64) -> RunContext {
    RunContext {
        run: row.id.clone(),
        project: row.project.clone(),
        flow: row.flow.clone(),
        actor: Actor::Run {
            flow: row.flow.clone(),
            run: row.id.clone(),
        },
        owner: row.owner.clone(),
        permissions: grant.permissions,
        host_commands: grant.host_commands,
        mode: row.mode,
        agent_override: row.agent_override.clone(),
        index: 0,
        now_ms: now,
    }
}

/// When the run fails for its wall time: fixed at start, or the default from its start.
pub(super) fn wall_deadline(row: &RunRow, meta: &RunMeta) -> u64 {
    meta.wall_ms.unwrap_or_else(|| {
        let seconds =
            crate::config::timer_trigger::duration(DEFAULT_WALL_TIME).unwrap_or(7 * 86_400);
        row.started_ms.saturating_add(seconds.saturating_mul(1000))
    })
}

fn is_uncertain(wait: &Wait) -> bool {
    wait.effect.as_str() == Some(UNCERTAIN_EFFECT)
}

/// Whether a wait is an uncertain call's decision.
pub(crate) fn uncertain_wait(wait: &Wait) -> bool {
    is_uncertain(wait)
}

/// `timeout after D`: the call's own `timeout` (`deadline` for `ask.host`), else the parked
/// time.
fn timeout_message(call: &Call, wait: &Wait) -> String {
    let given = ["timeout", "deadline"]
        .iter()
        .find_map(|key| call.args.get(*key).and_then(Json::as_str))
        .map(str::to_owned);
    let duration = given.unwrap_or_else(|| {
        let seconds = wait
            .deadline_ms
            .unwrap_or(wait.since_ms)
            .saturating_sub(wait.since_ms)
            / 1000;
        format!("{seconds}s")
    });
    format!("timeout after {duration}")
}

#[cfg(test)]
#[path = "step_tests.rs"]
mod tests;
