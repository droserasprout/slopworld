//! The engine loop (SW-690 M2): the service that moves runs forward. It owns scheduling only;
//! a run's state lives in `flows.sqlite3` between steps (`runs`), one step is `step`, starting
//! is `starts`, trigger and wait dispatch is `triggers`, user actions are `actions`.
//!
//! - **Lanes**: each run has at most one task stepping it; wakes for a busy run queue behind
//!   it (an overlong queue collapses to one state re-check), so a run's steps are serialized.
//!   Different runs step concurrently, at most [`MAX_STEPPING`] at once.
//! - **Loop** ([`Engine::run`]): resumes every live run once, then reads the outboxes after
//!   their saved positions whenever the event journal signals and on every tick; the tick
//!   also wakes waits past their deadline, re-checks every live run each [`RECHECK_MS`]
//!   (timeouts, wall time, owners gone, waits whose event was missed) and retries the pending
//!   cleanup of ended runs, retries evaluations the host could not run, fires schedules
//!   and prunes start counters.
//! - **Shutdown** ([`Engine::shutdown`]): no new lanes start and running steps start no further
//!   call; they get a short drain.
//!   A step cut off mid-call leaves a `started` journal entry, which the next start resolves
//!   (repeatable calls re-execute, others make the run uncertain).

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::Result;
use rusqlite::Connection;
use serde_json::Value as Json;
use tokio::sync::{Notify, Semaphore, oneshot};

use super::actions::{Act, ActError};
use super::evaluate::{Evaluation, Sources};
use super::host::EngineHost;
use super::isolate::{EvalUnavailable, evaluate_isolated};
use super::locks::KeyedLocks;
use super::runs::{self, JournalEntry};
use super::triggers::TriggerState;
use crate::flows::events::WorkspaceEvent;
use crate::flows::exec::Executor;
use crate::flows::store;

/// Runs stepping at once.
pub(crate) const MAX_STEPPING: usize = 8;
/// How often the loop ticks.
const TICK: Duration = Duration::from_secs(1);
/// How often every live run is re-checked.
pub(crate) const RECHECK_MS: u64 = 15_000;
/// How long a step whose evaluation could not run waits before it is tried again.
pub(crate) const RETRY_MS: u64 = 5_000;
/// Wakes queued for one run before they collapse into one state re-check.
const MAX_QUEUED_WAKES: usize = 16;
/// How often start counters older than a day are pruned.
const PRUNE_MS: u64 = 3_600_000;
/// How long shutdown waits for running steps.
const DRAIN: Duration = Duration::from_secs(3);

/// Why a run's lane is stepping it.
pub(crate) enum Wake {
    /// Started, resumed, or re-checked: step from what its rows say (a wait is re-checked
    /// without an event).
    Tick,
    /// A workspace event its wait may be waiting for.
    Event(Arc<WorkspaceEvent>),
    /// A user action that must not interleave with a step (retry, skip).
    Act(Act, oneshot::Sender<Result<(), ActError>>),
}

#[derive(Default)]
struct Lane {
    wakes: VecDeque<Wake>,
}

/// How a step's flow text is evaluated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Evaluator {
    /// In a `slopd flows-eval` child (always, outside tests).
    Isolated,
    /// In this process: the engine's tests, where the step logic is under test.
    #[cfg(test)]
    InProcess,
}

/// The engine. `X` is the executor (`DaemonExecutor` in the daemon, a fake in tests).
pub(crate) struct Engine<X> {
    pub(super) host: Arc<dyn EngineHost>,
    pub(super) executor: X,
    db: Db,
    evaluator: Evaluator,
    lanes: Mutex<HashMap<String, Lane>>,
    stepping: Arc<Semaphore>,
    /// Lanes alive (queued or stepping), for the shutdown drain.
    active: AtomicU64,
    drained: Notify,
    stopping: AtomicBool,
    /// Runs whose evaluation could not run, by when to try again.
    retries: Mutex<HashMap<String, u64>>,
    pub(super) triggers: Mutex<TriggerState>,
    /// Per flow (`project/flow`): its capacity decisions run one at a time (`capacity`).
    pub(super) flow_locks: KeyedLocks,
    /// Per run: a step holds it from its final guard through the start of a call's execution,
    /// a cancel while it ends the run (`step`, `actions`).
    pub(super) run_locks: KeyedLocks,
    /// Bumped on every run change; with `boot`, the `GET /api/runs` revision.
    revision: AtomicU64,
    boot: u32,
    /// Test hook: the next start's admission signals the first and waits on the second, in
    /// its blocking transaction with the store held.
    #[cfg(test)]
    pub(crate) admit_pause: Mutex<Option<AdmitPause>>,
}

/// [`Engine::admit_pause`]'s two ends: reached, then release.
#[cfg(test)]
pub(crate) type AdmitPause = (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>);

/// The engine's connection to `flows.sqlite3`, opened on first use. Every access runs on the
/// blocking pool; the mutex serializes them (writes take SQLite's lock anyway).
struct Db {
    path: PathBuf,
    conn: Arc<Mutex<Option<Connection>>>,
}

impl<X: Executor + 'static> Engine<X> {
    pub(crate) fn new(
        path: PathBuf,
        host: Arc<dyn EngineHost>,
        executor: X,
        evaluator: Evaluator,
    ) -> Self {
        Self {
            host,
            executor,
            db: Db {
                path,
                conn: Arc::default(),
            },
            evaluator,
            lanes: Mutex::default(),
            stepping: Arc::new(Semaphore::new(MAX_STEPPING)),
            active: AtomicU64::new(0),
            drained: Notify::new(),
            stopping: AtomicBool::new(false),
            retries: Mutex::default(),
            triggers: Mutex::default(),
            flow_locks: KeyedLocks::default(),
            run_locks: KeyedLocks::default(),
            revision: AtomicU64::new(0),
            boot: rand::random(),
            #[cfg(test)]
            admit_pause: Mutex::new(None),
        }
    }

    /// Runs `operation` on the engine's connection, on the blocking pool.
    pub(crate) async fn db<T, F>(&self, operation: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    {
        let conn = Arc::clone(&self.db.conn);
        let path = self.db.path.clone();
        tokio::task::spawn_blocking(move || {
            let mut slot = conn.lock().unwrap_or_else(PoisonError::into_inner);
            if slot.is_none() {
                *slot = Some(crate::flows::store::open(&path)?);
            }
            match slot.as_mut() {
                Some(db) => operation(db),
                None => anyhow::bail!("flows database is not open"),
            }
        })
        .await?
    }

    // ── Revision and pushes ──

    /// The `GET /api/runs` revision: changes whenever a run does.
    pub(crate) fn revision(&self) -> String {
        format!(
            "{:08x}-{}",
            self.boot,
            self.revision.load(Ordering::Acquire)
        )
    }

    /// After a commit that changed these runs: a new revision, then the push.
    pub(super) fn changed(&self, runs: Vec<String>) {
        self.revision.fetch_add(1, Ordering::AcqRel);
        self.host.runs_changed(runs);
    }

    // ── Lanes ──

    /// Queues `wake` for `run` and starts its lane when none is running.
    pub(crate) fn wake(self: &Arc<Self>, run: &str, wake: Wake) {
        if self.stopping() {
            if let Wake::Act(_, reply) = wake {
                drop(reply.send(Err(ActError::Unavailable(
                    "the flow engine is stopping".to_owned(),
                ))));
            }
            return;
        }
        let start = {
            let mut lanes = self.lanes.lock().unwrap_or_else(PoisonError::into_inner);
            let start = !lanes.contains_key(run);
            let lane = lanes.entry(run.to_owned()).or_default();
            queue(&mut lane.wakes, wake);
            start
        };
        if start {
            self.active.fetch_add(1, Ordering::AcqRel);
            let engine = Arc::clone(self);
            let run = run.to_owned();
            tokio::spawn(async move { engine.drive(run).await });
        }
    }

    /// A lane: steps `run` for each queued wake until none is left.
    async fn drive(self: Arc<Self>, run: String) {
        let permit = Arc::clone(&self.stepping).acquire_owned().await;
        loop {
            let next = {
                let mut lanes = self.lanes.lock().unwrap_or_else(PoisonError::into_inner);
                let next = lanes.get_mut(&run).and_then(|lane| lane.wakes.pop_front());
                if next.is_none() {
                    lanes.remove(&run);
                }
                next
            };
            let Some(wake) = next else { break };
            if self.stopping() {
                if let Wake::Act(_, reply) = wake {
                    drop(reply.send(Err(ActError::Unavailable(
                        "the flow engine is stopping".to_owned(),
                    ))));
                }
                continue;
            }
            self.wake_step(&run, wake).await;
        }
        drop(permit);
        if self.active.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.drained.notify_waiters();
        }
    }

    /// One wake of a lane. Failures to reach the database or the host leave the run as its
    /// rows say; the periodic re-check tries again.
    async fn wake_step(self: &Arc<Self>, run: &str, wake: Wake) {
        match wake {
            Wake::Act(act, reply) => self.act_in_lane(run, act, reply).await,
            Wake::Tick => {
                if let Err(error) = self.step(run, None).await {
                    tracing::warn!(run, "flow run step failed: {error:#}");
                }
            }
            Wake::Event(event) => {
                if let Err(error) = self.step(run, Some(&event)).await {
                    tracing::warn!(run, "flow run step failed: {error:#}");
                }
            }
        }
    }

    /// Whether the engine is shutting down.
    pub(super) fn stopping(&self) -> bool {
        self.stopping.load(Ordering::Acquire)
    }

    /// Whether `run`'s lane is queued or stepping.
    pub(super) fn lane_active(&self, run: &str) -> bool {
        self.lanes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(run)
    }

    /// Remembers to step `run` again after [`RETRY_MS`] (its evaluation could not run).
    pub(super) fn retry_later(&self, run: &str) {
        let at = self.host.now_ms().saturating_add(RETRY_MS);
        self.retries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(run.to_owned(), at);
    }

    // ── Evaluation ──

    /// One evaluation of a run's flow text against its journal. `Err`: the host could not
    /// evaluate (busy, spawn failure); the step is retried, never failed.
    pub(super) async fn evaluate(
        &self,
        sources: &Sources,
        entry: &str,
        inputs: &Json,
        event: Option<&Json>,
        journal: &[JournalEntry],
    ) -> Result<Evaluation, EvalUnavailable> {
        match self.evaluator {
            Evaluator::Isolated => evaluate_isolated(sources, entry, inputs, event, journal).await,
            #[cfg(test)]
            Evaluator::InProcess => Ok(super::evaluate::evaluate_with(
                sources,
                entry,
                inputs,
                event,
                &super::replay::Replay::new(journal),
                super::evaluate::Limits::default(),
            )),
        }
    }

    // ── The loop ──

    /// The engine's loop; returns only when shut down.
    pub(crate) async fn run(self: Arc<Self>) {
        self.resume().await;
        let appended = self.host.appended();
        let mut ticks = tokio::time::interval(TICK);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut recheck_at = self.host.now_ms().saturating_add(RECHECK_MS);
        let mut prune_at = 0;
        while !self.stopping() {
            // Registered before reading, so an append during the read is not lost.
            let notified = appended.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            self.read_events().await;
            let now = self.host.now_ms();
            if let Err(error) = self.wake_due(now).await {
                tracing::warn!("flow wait deadlines: {error:#}");
            }
            if now >= recheck_at {
                recheck_at = now.saturating_add(RECHECK_MS);
                if let Err(error) = self.wake_all().await {
                    tracing::warn!("re-checking flow runs failed: {error:#}");
                }
            }
            if let Err(error) = self.fire_schedules(now).await {
                tracing::warn!("flow schedules: {error:#}");
            }
            if now >= prune_at {
                prune_at = now.saturating_add(PRUNE_MS);
                let before = now.saturating_sub(24 * 3_600_000);
                if let Err(error) = self.db(move |db| runs::prune_counters(db, before)).await {
                    tracing::warn!("pruning flow start counters: {error:#}");
                }
            }
            tokio::select! {
                () = &mut notified => {}
                _ = ticks.tick() => {}
            }
        }
    }

    /// After a start: fails runs whose rows no longer decode and wakes every other live run,
    /// so running runs continue, waits are re-checked and crashed calls are resolved.
    pub(crate) async fn resume(self: &Arc<Self>) {
        let live = match self.db(|db| runs::list_live_runs(db)).await {
            Ok(live) => live,
            Err(error) => {
                tracing::error!("reading live flow runs failed: {error:#}");
                return;
            }
        };
        for (run, reason) in live.broken {
            let message = format!("the run's stored state is unreadable: {reason}");
            if let Err(error) = self.fail_broken(&run, &message).await {
                tracing::warn!(run, "failing an unreadable run: {error:#}");
            }
        }
        for run in live.runs {
            self.wake(&run.id, Wake::Tick);
        }
        if let Err(error) = self.wake_cleanups().await {
            tracing::warn!("reading pending flow run cleanups failed: {error:#}");
        }
    }

    /// Wakes ended runs whose cleanup is still pending: their lane retries it.
    async fn wake_cleanups(self: &Arc<Self>) -> Result<()> {
        for run in self.db(|db| store::pending_cleanups(db)).await? {
            self.wake(&run, Wake::Tick);
        }
        Ok(())
    }

    /// Wakes runs whose wait is past its deadline and runs whose retry is due.
    pub(super) async fn wake_due(self: &Arc<Self>, now: u64) -> Result<()> {
        let due = self.db(move |db| runs::due_waits(db, now)).await?;
        for run in due {
            self.wake(&run, Wake::Tick);
        }
        let retries: Vec<String> = {
            let mut retries = self.retries.lock().unwrap_or_else(PoisonError::into_inner);
            let due: Vec<String> = retries
                .iter()
                .filter(|(_, at)| **at <= now)
                .map(|(run, _)| run.clone())
                .collect();
            for run in &due {
                retries.remove(run);
            }
            due
        };
        for run in retries {
            self.wake(&run, Wake::Tick);
        }
        Ok(())
    }

    /// Wakes every live run for a state re-check, and every ended run whose cleanup is still
    /// pending.
    pub(crate) async fn wake_all(self: &Arc<Self>) -> Result<()> {
        for run in self.db(|db| runs::live_run_ids(db)).await? {
            self.wake(&run, Wake::Tick);
        }
        self.wake_cleanups().await
    }

    /// Stops starting lanes and waits a little for running steps. Called before the loop's
    /// task is aborted at daemon shutdown.
    pub(crate) async fn shutdown(&self) {
        self.stopping.store(true, Ordering::Release);
        let drained = self.drained.notified();
        tokio::pin!(drained);
        drained.as_mut().enable();
        if self.active.load(Ordering::Acquire) == 0 {
            return;
        }
        if tokio::time::timeout(DRAIN, drained).await.is_err() {
            tracing::warn!("flow runs still stepping at shutdown; they resume at the next start");
        }
    }

    /// Whether `run`'s lane is queued or stepping (tests wait for quiet).
    #[cfg(test)]
    pub(crate) fn busy(&self) -> bool {
        self.active.load(Ordering::Acquire) > 0
    }
}

/// Queues a wake. Actions always queue; a full queue of event and tick wakes collapses into
/// one tick (a re-check reads state, so nothing an event would have shown is lost; event
/// waits scan the outboxes on a tick).
fn queue(wakes: &mut VecDeque<Wake>, wake: Wake) {
    if matches!(wake, Wake::Act(..)) {
        wakes.push_back(wake);
        return;
    }
    if matches!(wakes.back(), Some(Wake::Tick)) && matches!(wake, Wake::Tick) {
        return;
    }
    let passive = wakes
        .iter()
        .filter(|queued| !matches!(queued, Wake::Act(..)))
        .count();
    if passive >= MAX_QUEUED_WAKES {
        wakes.retain(|queued| matches!(queued, Wake::Act(..)));
        wakes.push_back(Wake::Tick);
        return;
    }
    wakes.push_back(wake);
}

#[cfg(test)]
#[path = "service_tests.rs"]
mod tests;
