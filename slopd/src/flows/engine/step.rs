//! One step of a run: from its rows to its next resting point (a wait, an uncertain call, its
//! end). Stages:
//!
//! 1. **Guards**: wall time, then the flow's grant (deleted flow or departed owner fail the
//!    run); the grant becomes the [`RunContext`].
//! 2. **Resume**: a call left `started` is either parked (its wait is re-checked, or timed
//!    out past its deadline), uncertain (its decision is read back), or was cut off by a
//!    crash (repeatable calls and dry runs re-execute; others make the run uncertain).
//! 3. **Advance**: evaluate against the journal. `Next(call)` is journaled `started` (a spawn
//!    holding its worker reservation in the same transaction), guarded, executed, then
//!    recorded or parked; `Done` is guarded, then finishes the run, as `Failed` does. Repeats
//!    until the run parks or ends.
//!
//! The guards (grant first, clock after it) are read again right before every execution and
//! before success, after every await of the preparation: a call may run long, a grant read
//! may be slow. A run that must fail fails before the call; a grant that cannot be read puts
//! the call back as it was (`Before`).
//!
//! Every write checks the run is still live in the same statement (`runs`), so a run
//! cancelled while a call executes simply stops here. What one outcome changes (journal,
//! wait, status, worker counter) commits in one transaction. A cancelled run's lane finishes
//! its pending cleanup (`actions`).

use std::sync::Arc;

use anyhow::Result;
use serde_json::{Value as Json, json};

use super::DEFAULT_WALL_TIME;
use super::evaluate::Step;
use super::host::{DecisionStatus, UncertainAsk};
use super::isolate::EvalUnavailable;
use super::meta::{self, RunMeta};
use super::runs::{self, Finish, JournalEntry, RunRow, Settle, UNCERTAIN_EFFECT, Wait, WorkerCaps};
use super::service::Engine;
use crate::flows::api::call::Call;
use crate::flows::api::decl::FlowDecl;
use crate::flows::events::{Actor, EventKind, WorkspaceEvent};
use crate::flows::exec::{Checked, Executed, Executor, RunContext};
use crate::flows::store::{self, FlowMode, JournalState, Outcome, RunStatus, WaitSpec};

/// Where resuming a run's in-flight call left it.
pub(super) enum Resumed {
    /// Nothing in flight (any more): evaluate.
    Ready,
    /// Still parked, uncertain, or ended: stop here.
    Stopped,
}

/// Whether a call about to execute may: the flow's worker limits refuse a spawn.
enum Dispatch {
    Go,
    /// The engine's refusal, recorded as the call's error.
    Refused(String),
    /// The run ended meanwhile.
    Stopped,
}

/// What an unreadable grant right before a call's execution restores, so the call stays as
/// it was before (never executed, never wrongly uncertain).
#[derive(Clone, Copy)]
pub(super) enum Before<'a> {
    /// A new call: its `started` row is taken back and dispatched anew.
    New,
    /// A retried uncertain call: uncertain again, parked on its decision wait when there is
    /// one (the Inbox's answer is applied again), else asked anew.
    Retried(Option<&'a Wait>),
    /// A repeatable call re-executed after a crash: it stays as the crash left it.
    Resumed,
}

/// What the guards say now.
pub(super) enum Guarded {
    Go(Box<RunContext>),
    /// Why the run fails.
    Fail(String),
}

/// Which journal row a dispatch holds.
#[derive(Clone, Copy)]
enum Journal {
    /// A new call: journaled `started` by the dispatch.
    New { line: Option<u32> },
    /// The uncertain call in flight at its index, retried: it holds its row (and its worker
    /// reservation) already.
    InFlight,
}

impl<X: Executor + 'static> Engine<X> {
    /// Steps `run` once; `event` is the workspace event that woke it, if any.
    pub(super) async fn step(
        self: &Arc<Self>,
        run: &str,
        event: Option<&WorkspaceEvent>,
    ) -> Result<()> {
        let id = run.to_owned();
        let Some(row) = self.db(move |db| runs::load_run(db, &id)).await? else {
            return Ok(());
        };
        if !row.status.is_live() {
            // Woken after its cancel (or by recovery): nothing of the run runs any more.
            if row.status == RunStatus::Cancelled {
                let ctx = self.cleanup_context(&row).await;
                self.clean_up_in_lane(&row, &ctx).await?;
            }
            return Ok(());
        }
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
        match self.verdict(row).await {
            Ok(Guarded::Go(ctx)) => Ok(Some(*ctx)),
            Ok(Guarded::Fail(message)) => {
                self.fail_parked(row, &message).await?;
                Ok(None)
            }
            // A failed read is no verdict: the run steps again later.
            Err(error) => {
                self.retry_later(&row.id);
                Err(error)
            }
        }
    }

    /// The guards' verdict: the grant is read first and the clock after it, so no await
    /// separates the wall-time check from what the caller does next. `Err`: the grant could
    /// not be read.
    async fn verdict(&self, row: &RunRow) -> Result<Guarded> {
        let grant = self
            .host
            .grant(&row.project, &row.flow)
            .await
            .map_err(|error| error.context("reading the flow's grant"))?;
        let now = self.host.now_ms();
        let (_, meta) = meta::split(&row.inputs);
        if now >= wall_deadline(row, &meta) {
            return Ok(Guarded::Fail("the run exceeded its wall time".to_owned()));
        }
        Ok(match grant {
            Ok(grant) => Guarded::Go(Box::new(context(row, grant, now))),
            Err(gone) => Guarded::Fail(gone.message()),
        })
    }

    /// Fails a run from outside its flow (a guard): its open decisions go with it.
    async fn fail_parked(&self, row: &RunRow, message: &str) -> Result<()> {
        self.finish(
            row,
            Finish::Failed(message.to_owned()),
            Settle::Lane { unexecuted: None },
        )
        .await?;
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
                self.reopen(row, ctx).await?;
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
                self.execute_call(row, ctx, last.idx, &last.call, Before::Resumed)
                    .await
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
                    match self
                        .time_out_decision(ctx, entry, wait, decision, deadline, event)
                        .await?
                    {
                        Some(outcome) => outcome,
                        // Answered, but the answer could not be read: read it again later.
                        None => {
                            self.retry_later(&row.id);
                            return Ok(Resumed::Stopped);
                        }
                    }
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
            .db(move |db| runs::end_wait(db, &id, idx, &outcome, now))
            .await;
        if self.stopped_by_cancel(row, ctx, recorded).await? {
            return Ok(Resumed::Stopped);
        }
        self.changed(vec![row.id.clone()]);
        Ok(Resumed::Ready)
    }

    /// A decision wait past its deadline. The decision carries the deadline, so the Inbox
    /// decides answer against deadline in its one transition (expiry or answer, by stored
    /// times); the engine's withdrawal is the same transition. An answer stored at or before
    /// the deadline (also one a restart found unread) is the call's outcome; anything else is
    /// the timeout. `None`: answered in time, but the answer could not be read now.
    async fn time_out_decision(
        &self,
        ctx: &RunContext,
        entry: &JournalEntry,
        wait: &Wait,
        decision: &str,
        deadline: u64,
        event: Option<&WorkspaceEvent>,
    ) -> Result<Option<Outcome>> {
        let timeout = Outcome::Error(timeout_message(&entry.call, wait));
        if self.host.withdraw(decision).await? {
            return Ok(Some(timeout));
        }
        match self.host.decision(decision).await? {
            // A decision asked without a deadline of its own (before it carried one) may hold
            // a late answer: its stored time decides.
            DecisionStatus::Answered { at_ms, .. } if at_ms <= deadline => {}
            DecisionStatus::Answered { .. } | DecisionStatus::Closed => return Ok(Some(timeout)),
            // Not withdrawn, yet open: no verdict.
            DecisionStatus::Open => return Ok(None),
        }
        Ok(
            match self
                .executor
                .check(ctx, &entry.call, &wait.spec, event)
                .await
            {
                Checked::Ready(outcome) => Some(outcome),
                Checked::Pending => None,
            },
        )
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
            DecisionStatus::Answered { choice, .. } => match choice.as_str() {
                "retry" => {
                    let caps = match self.retry_caps(row, &entry.call).await? {
                        Ok(caps) => caps,
                        Err(unavailable) => {
                            // The answer stays: the next step retries.
                            tracing::info!(run = %row.id, "flow replay unavailable, retrying: {unavailable}");
                            self.retry_later(&row.id);
                            return Ok(Resumed::Stopped);
                        }
                    };
                    self.retry(row, ctx, entry, caps, Some(wait)).await
                }
                "skip" => {
                    self.skip(row, ctx, entry.idx).await?;
                    Ok(Resumed::Ready)
                }
                "cancel" => {
                    self.cancel_in_lane(row, &Actor::Host).await?;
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

    /// The worker limits a retried uncertain call is held against: those of the run's pinned
    /// declaration, which only an evaluation reads. Only a replay that reaches the pending
    /// call with its declaration is a verdict; anything else (no child, over its limits, a
    /// failure) is `Err` and a retry later. `None` for calls that are not a spawn.
    pub(super) async fn retry_caps(
        &self,
        row: &RunRow,
        call: &Call,
    ) -> Result<Result<Option<WorkerCaps>, EvalUnavailable>> {
        if worker_caps(row, None, call).is_none() {
            return Ok(Ok(None));
        }
        let pinned = row.clone();
        let (entry, sources) = self.db(move |db| runs::run_sources(db, &pinned)).await?;
        let id = row.id.clone();
        let journal = self.db(move |db| runs::load_journal(db, &id)).await?;
        let (inputs, meta) = meta::split(&row.inputs);
        let evaluation = match self
            .evaluate(&sources, &entry, &inputs, meta.event.as_ref(), &journal)
            .await
        {
            Ok(evaluation) => evaluation,
            Err(unavailable) => return Ok(Err(unavailable)),
        };
        let reached = matches!(&evaluation.step, Step::Next(next) if next == call);
        match evaluation.declaration.as_ref() {
            Some(declaration) if reached => Ok(Ok(worker_caps(row, Some(declaration), call))),
            _ => Ok(Err(EvalUnavailable(format!(
                "the replay did not reach the pending {} with its declaration",
                call.name
            )))),
        }
    }

    /// Executes the uncertain call at `entry` again, as the user chose: a spawn is held
    /// against the flow's worker limits first (reusing its reservation), and a refusal is
    /// its error. The decision wait goes either way.
    pub(super) async fn retry(
        &self,
        row: &RunRow,
        ctx: &mut RunContext,
        entry: &JournalEntry,
        caps: Option<WorkerCaps>,
        wait: Option<&Wait>,
    ) -> Result<Resumed> {
        ctx.index = u32::try_from(entry.idx).unwrap_or(u32::MAX);
        match self
            .dispatch(row, ctx, entry.idx, &entry.call, Journal::InFlight, caps)
            .await?
        {
            Dispatch::Stopped => Ok(Resumed::Stopped),
            Dispatch::Refused(refusal) => {
                let (id, idx, now) = (row.id.clone(), entry.idx, ctx.now_ms);
                let outcome = Outcome::Error(refusal);
                let recorded = self
                    .db(move |db| runs::end_wait(db, &id, idx, &outcome, now))
                    .await;
                if self.stopped_by_cancel(row, ctx, recorded).await? {
                    return Ok(Resumed::Stopped);
                }
                self.changed(vec![row.id.clone()]);
                Ok(Resumed::Ready)
            }
            Dispatch::Go => {
                self.reopen(row, ctx).await?;
                self.execute_call(row, ctx, entry.idx, &entry.call, Before::Retried(wait))
                    .await
            }
        }
    }

    /// Back to `running` without a wait: the uncertain call still in flight for a retry, or a
    /// wait or status a crash left after the outcome.
    pub(super) async fn reopen(&self, row: &RunRow, ctx: &RunContext) -> Result<()> {
        let (id, now) = (row.id.clone(), ctx.now_ms);
        self.db(move |db| runs::reopen(db, &id, now)).await?;
        self.changed(vec![row.id.clone()]);
        Ok(())
    }

    /// Records the uncertain call as skipped (replay raises "skipped by the user" there).
    pub(super) async fn skip(&self, row: &RunRow, ctx: &RunContext, idx: usize) -> Result<()> {
        let (id, now) = (row.id.clone(), ctx.now_ms);
        self.db(move |db| runs::skip_call(db, &id, idx, now))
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
                Step::Failed { message, line } => {
                    let message = match line {
                        Some(line) => format!("line {line}: {message}"),
                        None => message,
                    };
                    self.finish(
                        row,
                        Finish::Failed(message),
                        Settle::Lane { unexecuted: None },
                    )
                    .await?;
                    return Ok(());
                }
                Step::Done(value) => {
                    // Success too waits for the guards, read after every await: past its wall
                    // time the run fails.
                    if self.reguard(row, ctx).await? {
                        self.finish(row, Finish::Done(value), Settle::Lane { unexecuted: None })
                            .await?;
                    }
                    return Ok(());
                }
                Step::Next(call) => call,
            };
            // The journal's last call, still in flight, is never a new call: replay suspends
            // at it, and only resume or a retry dispatches it.
            if journal
                .last()
                .is_some_and(|last| last.state == JournalState::Started)
            {
                tracing::warn!(run = %row.id, "a step reached a call still in flight; resuming instead");
                return Ok(());
            }
            let idx = journal.len();
            ctx.index = u32::try_from(idx).unwrap_or(u32::MAX);
            let caps = worker_caps(row, evaluation.declaration.as_ref(), &call);
            let journaled = Journal::New {
                line: evaluation.line,
            };
            match self.dispatch(row, ctx, idx, &call, journaled, caps).await? {
                Dispatch::Stopped => return Ok(()),
                Dispatch::Refused(refusal) => {
                    // The engine's own refusal is the call's error: the script raises it there.
                    let (id, now, outcome) = (row.id.clone(), ctx.now_ms, Outcome::Error(refusal));
                    let recorded = self
                        .db(move |db| runs::record_outcome(db, &id, idx, &outcome, false, now))
                        .await;
                    if self.stopped_by_cancel(row, ctx, recorded).await? {
                        return Ok(());
                    }
                    continue;
                }
                Dispatch::Go => {}
            }
            match self.execute_call(row, ctx, idx, &call, Before::New).await? {
                Resumed::Ready => {}
                Resumed::Stopped => return Ok(()),
            }
        }
    }

    /// The guards again, mid-step: the run's row (its agent override), wall time and grant are
    /// read afresh into `ctx`. False when the run ended (failed by a guard, or cancelled).
    async fn reguard(&self, row: &RunRow, ctx: &mut RunContext) -> Result<bool> {
        let Some(current) = self.load_live(&row.id).await? else {
            return Ok(false);
        };
        let index = ctx.index;
        let Some(fresh) = self.guard(&current).await? else {
            return Ok(false);
        };
        *ctx = fresh;
        ctx.index = index;
        Ok(true)
    }

    /// Clears the call at `idx` to execute. A new call is journaled `started`; a spawn holds a
    /// reservation on the flow's worker limits in the same transaction (a retried one reuses
    /// its own), then the host's live workers are read: after the reservation committed, so
    /// a spawn that settled meanwhile counts as live.
    async fn dispatch(
        &self,
        row: &RunRow,
        ctx: &RunContext,
        idx: usize,
        call: &Call,
        journal: Journal,
        caps: Option<WorkerCaps>,
    ) -> Result<Dispatch> {
        let (id, now, started) = (row.id.clone(), ctx.now_ms, call.clone());
        let held = self
            .db(move |db| match (journal, caps) {
                (Journal::New { line }, None) => {
                    runs::record_started(db, &id, idx, &started, line, now).map(|()| None)
                }
                (Journal::New { line }, Some(caps)) => {
                    runs::record_spawn_started(db, &id, idx, &started, line, caps, now).map(Some)
                }
                (Journal::InFlight, None) => Ok(None),
                (Journal::InFlight, Some(caps)) => {
                    runs::recheck_spawn(db, &id, idx, caps, now).map(Some)
                }
            })
            .await;
        let reservation = match held {
            Ok(reservation) => reservation,
            Err(error) => {
                self.stopped_by_cancel(row, ctx, Err(error)).await?;
                return Ok(Dispatch::Stopped);
            }
        };
        if matches!(journal, Journal::New { .. }) {
            self.changed(vec![row.id.clone()]);
        }
        let (Some(reservation), Some(caps)) = (reservation, caps) else {
            return Ok(Dispatch::Go);
        };
        if let Some(refusal) = reservation.refusal {
            return Ok(Dispatch::Refused(refusal));
        }
        if let Some(cap) = caps.live {
            let live = self.host.live_workers(&row.project, &row.flow).await;
            // Re-read after the live workers: a reservation settled meanwhile is a live worker
            // now, and one whose worker is already visible is that worker. Each counts once.
            let others = reservation.others;
            let held = self.db(move |db| runs::held_now(db, &others)).await?;
            let spawning = held
                .iter()
                .filter(|held| held.unsettled)
                .filter(|held| {
                    !live
                        .iter()
                        .any(|worker| worker.run == held.run && !held.known.contains(&worker.agent))
                })
                .count();
            if live.len().saturating_add(spawning) >= usize::try_from(cap).unwrap_or(usize::MAX) {
                let spawning = if spawning > 0 {
                    format!(" and is spawning {spawning}")
                } else {
                    String::new()
                };
                return Ok(Dispatch::Refused(format!(
                    "the flow has {} live workers{spawning}; limits(live_workers={cap})",
                    live.len()
                )));
            }
        }
        Ok(Dispatch::Go)
    }

    /// Executes the call journaled `started` at `idx` and records its outcome or parks its
    /// wait.
    pub(super) async fn execute_call(
        &self,
        row: &RunRow,
        ctx: &mut RunContext,
        idx: usize,
        call: &Call,
        before: Before<'_>,
    ) -> Result<Resumed> {
        if !self.guard_call(row, ctx, idx, before).await? {
            return Ok(Resumed::Stopped);
        }
        ctx.index = u32::try_from(idx).unwrap_or(u32::MAX);
        let executed = self.executor.execute(ctx, call).await;
        let now = self.host.now_ms();
        ctx.now_ms = now;
        let worker = call.name == "worker.spawn" && row.mode != FlowMode::DryRun;
        let id = row.id.clone();
        match executed {
            Executed::Done(outcome) => {
                // Recording the outcome settles a spawn's reservation; a spawned worker counts.
                let spawned = worker && matches!(outcome, Outcome::Value(_));
                let settled = (worker, outcome.clone());
                let recorded = self
                    .db(move |db| runs::record_outcome(db, &id, idx, &outcome, spawned, now))
                    .await;
                if recorded.is_err() && settled.0 {
                    // The run ended while it spawned: the reservation settles anyway.
                    self.settle_spawn(row, idx, settled.1, spawned).await?;
                }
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
                // The wait, the status and a spawn's counter together: a crash between them
                // would leave a parked ask `running`.
                let parked = self
                    .db(move |db| runs::park(db, &id, &wait, status, worker, now))
                    .await;
                if parked.is_err() && worker {
                    let ended = Outcome::Error(
                        "the run ended while the spawned worker's wait was pending".to_owned(),
                    );
                    self.settle_spawn(row, idx, ended, true).await?;
                }
                if self.stopped_by_cancel(row, ctx, parked).await? {
                    return Ok(Resumed::Stopped);
                }
                self.changed(vec![row.id.clone()]);
                Ok(Resumed::Stopped)
            }
        }
    }

    /// The guards once more, right before the call executes (after every await of its
    /// dispatch). A run that must fail fails with the call settled as never executed; a grant
    /// that cannot be read puts the call back as it was (`before`) for a later step.
    async fn guard_call(
        &self,
        row: &RunRow,
        ctx: &mut RunContext,
        idx: usize,
        before: Before<'_>,
    ) -> Result<bool> {
        // Only a new call is known never to have executed; a retried one may have, before.
        let fresh = matches!(before, Before::New);
        let Some(current) = self.load_live(&row.id).await? else {
            // Ended meanwhile (a cancel outside the lane): the call does not execute now.
            if fresh {
                let never = Outcome::Error("not executed: the run ended first".to_owned());
                self.settle_spawn(row, idx, never, false).await?;
            }
            self.stopped_by_cancel(row, ctx, Err(anyhow::anyhow!("run {} ended", row.id)))
                .await?;
            return Ok(false);
        };
        match self.verdict(&current).await {
            Ok(Guarded::Go(fresh)) => {
                *ctx = *fresh;
                ctx.index = u32::try_from(idx).unwrap_or(u32::MAX);
                Ok(true)
            }
            Ok(Guarded::Fail(message)) => {
                let settle = Settle::Lane {
                    unexecuted: fresh.then_some(idx),
                };
                self.finish(row, Finish::Failed(message), settle).await?;
                Ok(false)
            }
            Err(error) => {
                self.put_back(row, idx, before).await?;
                self.retry_later(&row.id);
                Err(error)
            }
        }
    }

    /// Restores a call whose guards could not be read before it executed.
    async fn put_back(&self, row: &RunRow, idx: usize, before: Before<'_>) -> Result<()> {
        let (id, now) = (row.id.clone(), self.host.now_ms());
        match before {
            Before::New => self.db(move |db| runs::unstart(db, &id, idx)).await?,
            Before::Retried(Some(wait)) => {
                let wait = wait.clone();
                self.db(move |db| runs::park(db, &id, &wait, RunStatus::Uncertain, false, now))
                    .await?;
            }
            Before::Retried(None) => {
                self.db(move |db| runs::set_status(db, &id, RunStatus::Uncertain, now))
                    .await?;
            }
            Before::Resumed => return Ok(()),
        }
        self.changed(vec![row.id.clone()]);
        Ok(())
    }

    /// Settles a spawn whose run ended while it executed (no-op for a live run or another call).
    async fn settle_spawn(
        &self,
        row: &RunRow,
        idx: usize,
        outcome: Outcome,
        spawned: bool,
    ) -> Result<()> {
        let (id, now) = (row.id.clone(), self.host.now_ms());
        self.db(move |db| runs::settle_spawn(db, &id, idx, &outcome, spawned, now))
            .await?;
        Ok(())
    }

    /// After a write failed: whether the run had been ended meanwhile (cancelled while a call
    /// ran, or finished by a guard). The run's decisions are withdrawn again and a cancelled
    /// run's cleanup is marked pending again and run, for what the call just opened. Any other
    /// failure is returned.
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
                if status == RunStatus::Cancelled {
                    let (id, now) = (row.id.clone(), self.host.now_ms());
                    self.db(move |db| store::retry_cleanup(db, &id, now))
                        .await?;
                    self.clean_up_in_lane(row, ctx).await?;
                }
                Ok(true)
            }
            _ => Err(error),
        }
    }

    // ── Endings ──

    /// Ends a live run, journals `run.finished` and pushes. False when it had already ended.
    pub(super) async fn finish(
        &self,
        row: &RunRow,
        finish: Finish,
        settle: Settle,
    ) -> Result<bool> {
        let status = match &finish {
            Finish::Done(_) => RunStatus::Done,
            Finish::Failed(_) => RunStatus::Failed,
            Finish::Cancelled(_) => RunStatus::Cancelled,
        };
        let (id, now) = (row.id.clone(), self.host.now_ms());
        let ended = self
            .db(
                move |db| match runs::finish_run(db, &id, &finish, settle, now) {
                    Ok(()) => Ok(true),
                    Err(error) => match runs::load_run(db, &id)? {
                        Some(run) if !run.status.is_live() => Ok(false),
                        _ => Err(error),
                    },
                },
            )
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
        let settle = Settle::Lane { unexecuted: None };
        self.db(move |db| runs::finish_run(db, &id, &finish, settle, now))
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

/// The worker limits a call is held against: a spawn in a real run (no limits declared holds
/// a reservation against none). `None` for any other call.
pub(super) fn worker_caps(
    row: &RunRow,
    declaration: Option<&FlowDecl>,
    call: &Call,
) -> Option<WorkerCaps> {
    if call.name != "worker.spawn" || row.mode == FlowMode::DryRun {
        return None;
    }
    let limits = declaration.map(|declaration| &declaration.limits);
    Some(WorkerCaps {
        per_day: limits.and_then(|limits| limits.workers_per_day),
        live: limits.and_then(|limits| limits.live_workers),
    })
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
