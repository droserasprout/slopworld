//! One step of a run: from its rows to its next resting point (a wait, an uncertain call, its
//! end). Stages:
//!
//! 1. **Guards**: wall time, then the run's grant within the limits it pinned (a deleted
//!    flow fails the run); the grant becomes the [`RunContext`].
//! 2. **Resume**: a call left `started` is either parked (its wait is re-checked, and timed
//!    out when still pending past its deadline), uncertain (its decision is read back), or was
//!    cut off by a crash (repeatable calls and dry runs re-execute; others make the run uncertain).
//! 3. **Advance**: evaluate against the journal. `Next(call)` is journaled `started` (a spawn
//!    through its flow's capacity decision, which reserves it in the same transaction),
//!    guarded, executed, then recorded or parked; `Done` is guarded, then finishes the run, as
//!    `Failed` does. Repeats until the run parks or ends, or the engine is stopping: no new
//!    call starts then.
//!
//! The guards are read again right before every execution and before success, after every
//! await of the preparation: a call may run long, a grant read may be slow. Before an
//! execution the step holds the run's lock (`Engine::run_locks`), which a cancel takes too:
//! the grant is read, then the run is checked live, then the clock, then the executor's
//! future is polled once (the call starts) before the lock goes. A cancel therefore either
//! ends the run first, and the call never starts, or waits until it has started. A run that
//! must fail fails before the call; a grant that cannot be read puts the call back as it was
//! (`Before`).
//!
//! Every write checks the run is still live in the same statement (`runs`), so a run
//! cancelled while a call executes simply stops here. What one outcome changes (journal,
//! wait, status, a spawn's reservation) commits in one transaction. An ended run's lane
//! finishes its pending cleanup (`actions`).

use std::sync::Arc;

use anyhow::Result;
use serde_json::{Value as Json, json};

use super::DEFAULT_WALL_TIME;
use super::capacity::{self, Decision, Settled, Snapshot, WorkerCaps};
use super::evaluate::{Place, Step};
use super::host::{DecisionStatus, Gone, Grant, UncertainAsk};
use super::isolate::EvalUnavailable;
use super::meta::{self, RunMeta};
use super::runs::{self, Finish, JournalEntry, RunRow, Settle, UNCERTAIN_EFFECT, Wait};
use super::service::Engine;
use crate::flows::api::call::{Call, timeout_error};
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
    /// The engine's refusal, already recorded as the call's error.
    Refused,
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
enum Journal {
    /// A new call: journaled `started` by the dispatch.
    New { place: Option<Place> },
    /// The uncertain call in flight at its index, retried: it holds its row (and a spawn its
    /// reservation, unless its worker turned out to exist) already.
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
            // Woken after its end (a cancel, or recovery): nothing of the run runs any more;
            // a pending cleanup is finished here.
            self.clean_up_in_lane(&row).await?;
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

    /// Fails the run past its wall time or when its flow is gone; otherwise its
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
    /// not be read, and the run still has time to try again.
    async fn verdict(&self, row: &RunRow) -> Result<Guarded> {
        match self.read_grant(row).await {
            Ok(grant) => Ok(self.judge(row, grant)),
            Err(error) => self.overdue(row, self.host.now_ms()).ok_or(error),
        }
    }

    /// [`Self::verdict`] now, for an effect that waited after its step's guard: an error
    /// says why the run may no longer act. The run may end while its grant is read, so its
    /// row is read again last.
    pub(crate) async fn still_granted(&self, run: &str) -> Result<()> {
        let ended = || anyhow::anyhow!("run {run} has ended");
        let row = self.load_live(run).await?.ok_or_else(ended)?;
        if let Guarded::Fail(why) = self.verdict(&row).await? {
            anyhow::bail!(why);
        }
        self.load_live(run).await?.ok_or_else(ended).map(drop)
    }

    async fn read_grant(&self, row: &RunRow) -> Result<Result<Grant, Gone>> {
        let (_, meta) = meta::split(&row.inputs);
        self.run_grant(row, &meta)
            .await
            .map_err(|error| error.context("reading the flow's grant"))
    }

    /// The verdict on a grant just read: the clock is read here, with no await after it.
    fn judge(&self, row: &RunRow, grant: Result<Grant, Gone>) -> Guarded {
        let now = self.host.now_ms();
        if let Some(failed) = self.overdue(row, now) {
            return failed;
        }
        match grant {
            Ok(grant) => Guarded::Go(Box::new(context(row, grant, now))),
            Err(gone) => Guarded::Fail(gone.message()),
        }
    }

    fn overdue(&self, row: &RunRow, now: u64) -> Option<Guarded> {
        let (_, meta) = meta::split(&row.inputs);
        (now >= wall_deadline(row, &meta))
            .then(|| Guarded::Fail("the run exceeded its wall time".to_owned()))
    }

    /// The run's grant now, within the limits it pinned at start ([`RunMeta::limits`]).
    pub(super) async fn run_grant(&self, row: &RunRow, meta: &RunMeta) -> super::host::Granted {
        let Some(limits) = &meta.limits else {
            return Ok(Err(super::host::Gone::Unpinned));
        };
        self.host
            .grant(super::host::RunGrant {
                project: &row.project,
                flow: &row.flow,
                limits,
            })
            .await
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
            Some(wait) => {
                ctx.wait_deadline_ms = wait.deadline_ms;
                self.recheck(row, ctx, &last, &wait, event).await
            }
            None if row.status == RunStatus::Uncertain => {
                // Uncertain, but its decision was never parked (a crash in between).
                self.make_uncertain(row, ctx, &last).await?;
                Ok(Resumed::Stopped)
            }
            None if row.mode == FlowMode::DryRun || self.executor.repeatable(&last.call) => {
                // Cut off mid-call; safe to run again.
                let place = last.place.as_ref();
                self.execute_call(row, ctx, last.idx, &last.call, place, Before::Resumed)
                    .await
            }
            None => {
                self.make_uncertain(row, ctx, &last).await?;
                Ok(Resumed::Stopped)
            }
        }
    }

    /// Re-checks a parked wait: the executor reads the state, with the waking event when there
    /// is one. Still pending past its deadline, it ends (`timeout after D`, an error or, for a
    /// call that returns on a timeout, in its value): a step may come long after what it waits
    /// for happened. A sleep and a decision decide by their own times.
    async fn recheck(
        &self,
        row: &RunRow,
        ctx: &RunContext,
        entry: &JournalEntry,
        wait: &Wait,
        event: Option<&WorkspaceEvent>,
    ) -> Result<Resumed> {
        let mut timed_out = false;
        let expired = wait.deadline_ms.filter(|deadline| *deadline <= ctx.now_ms);
        let outcome = match (expired, &wait.spec) {
            (Some(_), WaitSpec::Sleep) => Outcome::Value(Json::Null),
            (Some(deadline), WaitSpec::Decision { decision }) => {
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
            (expired, spec) => {
                let mut checked = self.executor.check(ctx, &entry.call, spec, event).await;
                // Before a timeout, keep a matching wake even if retention already pruned it.
                // A wake from another project cannot rule out a match in the outboxes.
                if expired.is_some()
                    && checked == Checked::Pending
                    && event.is_some()
                    && matches!(spec, WaitSpec::Event { .. })
                {
                    checked = self.executor.check(ctx, &entry.call, spec, None).await;
                }
                match checked {
                    Checked::Ready(outcome) => outcome,
                    Checked::Pending if expired.is_some() => {
                        timed_out = true;
                        match self.expire(ctx, entry, wait).await {
                            Some(outcome) => outcome,
                            None => return Ok(Resumed::Stopped),
                        }
                    }
                    Checked::Pending | Checked::Unavailable => return Ok(Resumed::Stopped),
                }
            }
        };
        let (id, idx, now) = (row.id.clone(), entry.idx, ctx.now_ms);
        let recorded = self
            .db(move |db| runs::end_wait(db, &id, idx, &outcome, now))
            .await;
        if self.stopped_by_cancel(row, recorded).await? {
            return Ok(Resumed::Stopped);
        }
        // Only once the timeout is recorded: a re-check must not read what this ends as the
        // call's outcome.
        if timed_out {
            self.executor.timed_out(&wait.spec).await;
        }
        self.changed(vec![row.id.clone()]);
        Ok(Resumed::Ready)
    }

    /// The outcome of a wait whose deadline passed: its error, unless the call returns on a
    /// timeout. `None`: what to return could not be read, so the next check tries again.
    async fn expire(&self, ctx: &RunContext, entry: &JournalEntry, wait: &Wait) -> Option<Outcome> {
        let error = timeout_message(&entry.call, wait);
        if !entry.call.returns_on_timeout() {
            return Some(Outcome::Error(error));
        }
        let expired = self.executor.expire(ctx, &entry.call, &wait.spec, &error);
        match expired.await {
            Checked::Ready(outcome) => Some(outcome),
            Checked::Pending => Some(Outcome::Error(error)),
            Checked::Unavailable => None,
        }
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
                Checked::Pending | Checked::Unavailable => None,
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
            .place
            .as_ref()
            .map(|place| format!(", {place}"))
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
                    self.skip(row, ctx, entry).await?;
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

    /// Executes the uncertain call at `entry` again, as the user chose: a spawn goes through
    /// its flow's capacity decision first, which records a refusal as its error (dropping the
    /// decision wait). An accepted retry drops the wait here.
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
            Dispatch::Refused => Ok(Resumed::Ready),
            Dispatch::Go => {
                self.reopen(row, ctx).await?;
                let (place, before) = (entry.place.as_ref(), Before::Retried(wait));
                self.execute_call(row, ctx, entry.idx, &entry.call, place, before)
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

    /// Records the uncertain call as skipped (replay raises "skipped by the user" there). A
    /// skipped spawn's reservation settles by the flow's live workers, read under its capacity
    /// lock: its worker, if visible, binds it.
    pub(super) async fn skip(
        &self,
        row: &RunRow,
        ctx: &RunContext,
        entry: &JournalEntry,
    ) -> Result<()> {
        let (id, idx, now) = (row.id.clone(), entry.idx, ctx.now_ms);
        let spawn = worker_caps(row, None, &entry.call).is_some();
        let (capacity_lock, live) = if spawn {
            let lock = self.flow_locks.lock(&flow_key(row)).await;
            let live = self.host.live_workers(&row.project, &row.flow).await;
            (Some(lock), live)
        } else {
            (None, Vec::new())
        };
        self.db(move |db| runs::skip_call(db, &id, idx, &live, now))
            .await?;
        drop(capacity_lock);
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
            if self.stopped_by_cancel(row, counted).await? {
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
            // Between calls, a daemon that stops leaves the run here: the next start goes on
            // with this call, where one cut off mid-way would be uncertain.
            if self.stopping() {
                return Ok(());
            }
            let idx = journal.len();
            ctx.index = u32::try_from(idx).unwrap_or(u32::MAX);
            let caps = worker_caps(row, evaluation.declaration.as_ref(), &call);
            let journaled = Journal::New {
                place: evaluation.place.clone(),
            };
            match self.dispatch(row, ctx, idx, &call, journaled, caps).await? {
                Dispatch::Stopped => return Ok(()),
                // The engine's own refusal is the call's error: the script raises it there.
                Dispatch::Refused => continue,
                Dispatch::Go => {}
            }
            let place = evaluation.place.as_ref();
            match self
                .execute_call(row, ctx, idx, &call, place, Before::New)
                .await?
            {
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

    /// Clears the call at `idx` to execute. A new call is journaled `started`. A spawn goes
    /// through its flow's capacity decision, under the flow's lock: the reservations held are
    /// read, then the host's live workers, then one transaction binds visible workers, decides,
    /// and journals and reserves the call or records the refusal as its error (`capacity`).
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
        let Some(caps) = caps else {
            let Journal::New { place } = journal else {
                return Ok(Dispatch::Go);
            };
            let recorded = self
                .db(move |db| runs::record_started(db, &id, idx, &started, place.as_ref(), now))
                .await;
            if self.stopped_by_cancel(row, recorded).await? {
                return Ok(Dispatch::Stopped);
            }
            self.changed(vec![row.id.clone()]);
            return Ok(Dispatch::Go);
        };
        let _flow = self.flow_locks.lock(&flow_key(row)).await;
        let (project, flow) = (row.project.clone(), row.flow.clone());
        let before = self
            .db(move |db| capacity::open_keys(db, &project, &flow))
            .await?;
        let live = self.host.live_workers(&row.project, &row.flow).await;
        let seen = Snapshot { before, live };
        let decided = self
            .db(move |db| match journal {
                Journal::New { place } => {
                    capacity::decide_new(db, &id, idx, &started, place.as_ref(), caps, &seen, now)
                }
                Journal::InFlight => capacity::decide_retry(db, &id, idx, caps, &seen, now),
            })
            .await;
        let decision = match decided {
            Ok(decision) => decision,
            Err(error) => {
                self.stopped_by_cancel(row, Err(error)).await?;
                return Ok(Dispatch::Stopped);
            }
        };
        self.changed(vec![row.id.clone()]);
        Ok(match decision {
            Decision::Go => Dispatch::Go,
            Decision::Refused(refusal) => {
                tracing::debug!(run = %row.id, "worker spawn refused: {refusal}");
                Dispatch::Refused
            }
        })
    }

    /// Executes the call journaled `started` at `idx` and `place` and records its outcome or
    /// parks its wait. Under the run's lock: the final guards, then the call's start (the executor's
    /// future polled once); the rest of the call runs without it, so a cancel never waits on a
    /// long call.
    pub(super) async fn execute_call(
        &self,
        row: &RunRow,
        ctx: &mut RunContext,
        idx: usize,
        call: &Call,
        place: Option<&Place>,
        before: Before<'_>,
    ) -> Result<Resumed> {
        let run_lock = self.run_locks.lock(&row.id).await;
        if !self.guard_call(row, ctx, idx, before).await? {
            return Ok(Resumed::Stopped);
        }
        // Dispatch and the final grant read can both outlive the start of
        // shutdown. Restore the journal while the run lock still excludes cancel.
        if self.stopping() {
            self.put_back(row, idx, before).await?;
            return Ok(Resumed::Stopped);
        }
        ctx.index = u32::try_from(idx).unwrap_or(u32::MAX);
        ctx.place = place.cloned();
        let executed = {
            let mut execution = std::pin::pin!(self.executor.execute(ctx, call));
            let started = futures::poll!(execution.as_mut());
            drop(run_lock);
            match started {
                std::task::Poll::Ready(executed) => executed,
                std::task::Poll::Pending => execution.await,
            }
        };
        let now = self.host.now_ms();
        ctx.now_ms = now;
        let spawn = call.name == "worker.spawn" && row.mode != FlowMode::DryRun;
        let id = row.id.clone();
        match executed {
            Executed::Done(outcome) => {
                // Recording the outcome settles a spawn's reservation.
                let settled = Settled::from_outcome(&outcome);
                let recorded = self
                    .db(move |db| runs::record_outcome(db, &id, idx, &outcome, spawn, now))
                    .await;
                if recorded.is_err() && spawn {
                    // The run ended while it spawned: the reservation settles anyway.
                    self.settle_spawn(row, idx, settled).await?;
                }
                if self.stopped_by_cancel(row, recorded).await? {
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
                let settled = Settled::from_effect(&effect);
                let wait = Wait {
                    idx,
                    spec,
                    effect,
                    deadline_ms,
                    since_ms: now,
                };
                // The wait, the status and a spawn's reservation together: a crash between
                // them would leave a parked ask `running`.
                let parked = self
                    .db(move |db| runs::park(db, &id, &wait, status, spawn, now))
                    .await;
                if parked.is_err() && spawn {
                    self.settle_spawn(row, idx, settled).await?;
                }
                if self.stopped_by_cancel(row, parked).await? {
                    return Ok(Resumed::Stopped);
                }
                self.changed(vec![row.id.clone()]);
                Ok(Resumed::Stopped)
            }
        }
    }

    /// The guards once more, right before the call executes, under the run's lock: the grant
    /// is read, then the run is checked live (a cancel waits on the lock, so it either ended
    /// the run before this read or comes after the call started), then the clock. A run that
    /// must fail fails with the call settled as never executed; a grant that cannot be read
    /// puts the call back as it was (`before`) for a later step.
    async fn guard_call(
        &self,
        row: &RunRow,
        ctx: &mut RunContext,
        idx: usize,
        before: Before<'_>,
    ) -> Result<bool> {
        // Only a new call is known never to have executed; a retried one may have, before.
        let fresh = matches!(before, Before::New);
        let grant = match self.read_grant(row).await {
            Ok(grant) => grant,
            Err(error) => {
                if self.load_live(&row.id).await?.is_some() {
                    self.put_back(row, idx, before).await?;
                    self.retry_later(&row.id);
                    return Err(error);
                }
                self.ended_before_call(row, idx, fresh).await?;
                return Ok(false);
            }
        };
        let Some(current) = self.load_live(&row.id).await? else {
            self.ended_before_call(row, idx, fresh).await?;
            return Ok(false);
        };
        match self.judge(&current, grant) {
            Guarded::Go(fresh) => {
                *ctx = *fresh;
                ctx.index = u32::try_from(idx).unwrap_or(u32::MAX);
                Ok(true)
            }
            Guarded::Fail(message) => {
                let settle = Settle::Lane {
                    unexecuted: fresh.then_some(idx),
                };
                self.finish(row, Finish::Failed(message), settle).await?;
                Ok(false)
            }
        }
    }

    /// The run ended (a cancel) before its call started: a new call never executes, and its
    /// spawn's reservation is released.
    async fn ended_before_call(&self, row: &RunRow, idx: usize, fresh: bool) -> Result<()> {
        if fresh {
            self.settle_spawn(row, idx, Settled::Released).await?;
        }
        self.stopped_by_cancel(row, Err(anyhow::anyhow!("run {} ended", row.id)))
            .await?;
        Ok(())
    }

    /// Restores a call stopped before execution by shutdown or an unavailable guard.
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

    /// Settles the reservation of a spawn whose run ended (no-op for any other call).
    async fn settle_spawn(&self, row: &RunRow, idx: usize, settled: Settled) -> Result<()> {
        let (id, now) = (row.id.clone(), self.host.now_ms());
        self.db(move |db| capacity::settle(db, &id, idx, &settled, now))
            .await?;
        Ok(())
    }

    /// After a write failed: whether the run had been ended meanwhile (cancelled while a call
    /// ran, or finished by a guard). The run's decisions are withdrawn again and a cancelled
    /// run's cleanup is marked pending again, for what the call just opened; a pending cleanup
    /// runs. Any other failure is returned.
    async fn stopped_by_cancel(&self, row: &RunRow, written: Result<()>) -> Result<bool> {
        let Err(error) = written else {
            return Ok(false);
        };
        let id = row.id.clone();
        let now = self.db(move |db| runs::load_run(db, &id)).await?;
        match now.map(|now| now.status) {
            Some(status) if !status.is_live() => {
                // A decision the call just opened (ask.host) outlived the run's own cleanup.
                self.withdraw_decisions(&row.id).await;
                if status == RunStatus::Cancelled {
                    let (id, now) = (row.id.clone(), self.host.now_ms());
                    self.db(move |db| store::retry_cleanup(db, &id, now))
                        .await?;
                }
                self.clean_up_in_lane(row).await?;
                Ok(true)
            }
            _ => Err(error),
        }
    }

    // ── Endings ──

    /// Ends a live run, reports a failure, journals `run.finished` and pushes. False when it
    /// had already ended, so a failure is reported once.
    /// From the lane, the run's pending cleanup (its open reservations) runs next; a failed
    /// one stays for recovery.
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
        let (ended, failed) = self
            .db(
                move |db| match runs::end_run(db, &id, &finish, settle, now) {
                    Ok(failed) => Ok((true, failed)),
                    Err(error) => match runs::load_run(db, &id)? {
                        Some(run) if !run.status.is_live() => Ok((false, None)),
                        _ => Err(error),
                    },
                },
            )
            .await?;
        if !ended {
            return Ok(false);
        }
        if let Some(failed) = failed {
            self.host.run_failed(failed).await;
        }
        // Whatever ended it, no question of the run stays open.
        self.withdraw_decisions(&row.id).await;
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
        if matches!(settle, Settle::Lane { .. })
            && let Err(error) = self.clean_up_in_lane(row).await
        {
            tracing::warn!(run = %row.id, "cleaning up an ended run, retrying later: {error:#}");
        }
        Ok(true)
    }

    /// Withdraws an ended run's open questions. A failure is logged: the run's pending
    /// cleanup, marked in the transaction that ended it with a question open, tries again.
    async fn withdraw_decisions(&self, run: &str) -> bool {
        match self.host.withdraw_run(run).await {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!(run, "withdrawing an ended run's decisions: {error:#}");
                false
            }
        }
    }

    /// Fails a run whose row does not decode (found at resume).
    pub(super) async fn fail_broken(&self, run: &str, message: &str) -> Result<()> {
        let (id, now, finish) = (
            run.to_owned(),
            self.host.now_ms(),
            Finish::Failed(message.to_owned()),
        );
        let settle = Settle::Lane { unexecuted: None };
        let failed = self
            .db(move |db| runs::end_run(db, &id, &finish, settle, now))
            .await?;
        if let Some(failed) = failed {
            self.host.run_failed(failed).await;
        }
        if self.withdraw_decisions(run).await {
            // Its lane cannot read the row, so nothing else would clear what this just did.
            let id = run.to_owned();
            self.db(move |db| runs::clear_withdrawn(db, &id)).await?;
        }
        self.changed(vec![run.to_owned()]);
        Ok(())
    }
}

/// The context a run's calls execute in now.
pub(super) fn context(row: &RunRow, grant: Grant, now: u64) -> RunContext {
    RunContext {
        run: row.id.clone(),
        project: row.project.clone(),
        flow: row.flow.clone(),
        actor: Actor::Run {
            flow: row.flow.clone(),
            run: row.id.clone(),
        },
        limits: meta::split(&row.inputs).1.limits,
        permissions: grant.permissions,
        host_commands: grant.host_commands,
        mode: row.mode,
        agent_override: row.agent_override.clone(),
        index: 0,
        place: None,
        wait_deadline_ms: None,
        now_ms: now,
    }
}

/// The capacity lock's key for a run's flow.
pub(super) fn flow_key(row: &RunRow) -> String {
    format!("{}/{}", row.project, row.flow)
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
    let duration = call.timeout().map(str::to_owned).unwrap_or_else(|| {
        let seconds = wait
            .deadline_ms
            .unwrap_or(wait.since_ms)
            .saturating_sub(wait.since_ms)
            / 1000;
        format!("{seconds}s")
    });
    timeout_error(&duration)
}

#[cfg(test)]
#[path = "step_tests.rs"]
mod tests;
