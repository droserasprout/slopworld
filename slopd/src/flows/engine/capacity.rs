//! A flow's worker capacity (`limits(workers_per_day=, live_workers=)`): the `reservations`
//! rows of `flows.sqlite3` and every decision over them. `step` dispatches through it under
//! the flow's lock (`service::Engine::flow_lock`), so capacity decisions of one flow never
//! interleave; `runs` calls the settling helpers inside its own step transactions.
//!
//! - **Reservation**: one per dispatched `worker.spawn` attempt (run, journal position,
//!   attempt). `open` until the spawn's agent is known, then `bound` to that agent's stable
//!   identity, or `released` when no worker came of it. A retried uncertain spawn reuses its
//!   open reservation; when its original worker turned out to exist (bound), it opens the next
//!   attempt.
//! - **Binding**: when the spawn's outcome or wait is recorded, or when a capacity decision
//!   sees a live worker of a run that no reservation is bound to while that run holds an open
//!   one (a crash cut the spawn off after the worker started). The daily count is charged at
//!   binding, never at release.
//! - **In use** (`live_workers`): open reservations, plus live workers and agents bound since
//!   the decision first read the reservations, deduplicated by agent identity. Per day: the
//!   charged workers of the last day plus open reservations.
//! - **Holding**: open reservations of live runs, and of ended runs whose cleanup is pending
//!   (`cleanups`): that cleanup binds or releases them. Any other open row is ignored.

use std::collections::BTreeSet;

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use super::evaluate::Place;
use super::host::LiveWorker;
use super::runs::{self, Counter};
use crate::flows::api::call::Call;
use crate::flows::store::{Outcome, RunStatus};

/// A flow's worker limits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct WorkerCaps {
    pub(crate) per_day: Option<u32>,
    pub(crate) live: Option<u32>,
}

/// A reservation's key.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ResKey {
    pub(crate) run: String,
    pub(crate) idx: usize,
    pub(crate) attempt: i64,
}

/// A capacity decision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    /// Reserved: the spawn may execute.
    Go,
    /// Refused, and the refusal recorded as the call's error in the same transaction.
    Refused(String),
}

/// How a spawn's reservation settles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Settled {
    /// A worker exists: bound to its agent (`None` when the outcome does not name one) and
    /// charged against the day.
    Agent(Option<String>),
    /// No worker came of it.
    Released,
}

impl Settled {
    /// From a spawn's recorded outcome: a `Worker` value names its agent; an error spawned none.
    pub(crate) fn from_outcome(outcome: &Outcome) -> Self {
        match outcome {
            Outcome::Value(value) => Settled::Agent(agent_of(value)),
            Outcome::Error(_) => Settled::Released,
        }
    }

    /// From a spawn that parks on its worker's task: the wait's effect is the `Worker`.
    pub(crate) fn from_effect(effect: &serde_json::Value) -> Self {
        Settled::Agent(agent_of(effect))
    }
}

fn agent_of(worker: &serde_json::Value) -> Option<String> {
    worker
        .pointer("/agent/id")
        .and_then(serde_json::Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

/// Open reservations that hold capacity, as SQL over `reservations r`.
const HOLDING: &str = "r.state = 'open' AND (
       EXISTS (SELECT 1 FROM runs u WHERE u.id = r.run_id
                AND u.status NOT IN ('done', 'failed', 'cancelled'))
       OR EXISTS (SELECT 1 FROM cleanups c WHERE c.run_id = r.run_id))";

// ── Decisions (under the flow's lock) ──

/// The flow's holding reservations, read before the live workers are: a reservation among
/// them bound by the time of the decision names a worker that may be missing from that
/// snapshot.
pub(crate) fn open_keys(db: &Connection, project: &str, flow: &str) -> Result<Vec<ResKey>> {
    let mut statement = db.prepare(&format!(
        "SELECT r.run_id, r.idx, r.attempt FROM reservations r
         WHERE r.project = ?1 AND r.flow = ?2 AND {HOLDING} ORDER BY r.run_id, r.idx, r.attempt"
    ))?;
    let keys = statement
        .query_map(params![project, flow], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get(2)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    keys.into_iter()
        .map(|(run, idx, attempt)| {
            Ok(ResKey {
                run,
                idx: usize::try_from(idx)?,
                attempt,
            })
        })
        .collect()
}

/// A new spawn at `idx`: in one transaction, binds visible workers, decides against `caps`,
/// journals the call `started`, and either reserves it or records the refusal as its error.
#[expect(
    clippy::too_many_arguments,
    reason = "the call to journal, the caps, and the snapshot the decision reads"
)]
pub(crate) fn decide_new(
    db: &mut Connection,
    run: &str,
    idx: usize,
    call: &Call,
    place: Option<&Place>,
    caps: WorkerCaps,
    seen: &Snapshot,
    now_ms: u64,
) -> Result<Decision> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (project, flow) = run_flow(&tx, run)?;
    bind_visible(&tx, &project, &flow, &seen.live, now_ms)?;
    let refusal = refusal(&tx, &project, &flow, caps, seen, None, now_ms)?;
    runs::insert_started(&tx, run, idx, call, place, now_ms)?;
    let decision = match refusal {
        None => {
            tx.execute(
                "INSERT INTO reservations (run_id, idx, attempt, project, flow, state, created_ms)
                 VALUES (?1, ?2, 0, ?3, ?4, 'open', ?5)",
                params![run, sql(idx)?, project, flow, ms(now_ms)],
            )?;
            Decision::Go
        }
        Some(refusal) => {
            runs::record_finished(&tx, run, idx, &Outcome::Error(refusal.clone()), now_ms)?;
            Decision::Refused(refusal)
        }
    };
    tx.commit()?;
    Ok(decision)
}

/// A retried uncertain spawn at `idx`: in one transaction, binds visible workers (its own
/// original worker among them), decides against `caps` without counting its own attempts,
/// and either reserves (reusing its open attempt, or opening the next one when the original
/// is bound) or records the refusal: the call's error, its wait dropped, the run running,
/// and an attempt still open released.
pub(crate) fn decide_retry(
    db: &mut Connection,
    run: &str,
    idx: usize,
    caps: WorkerCaps,
    seen: &Snapshot,
    now_ms: u64,
) -> Result<Decision> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (project, flow) = run_flow(&tx, run)?;
    bind_visible(&tx, &project, &flow, &seen.live, now_ms)?;
    let refusal = refusal(&tx, &project, &flow, caps, seen, Some((run, idx)), now_ms)?;
    let current = current_attempt(&tx, run, idx)?;
    let decision = match refusal {
        None => {
            match current {
                Some((_, state)) if state == "open" => {}
                Some((attempt, _)) => {
                    open_attempt(&tx, run, idx, attempt + 1, &project, &flow, now_ms)?
                }
                None => open_attempt(&tx, run, idx, 0, &project, &flow, now_ms)?,
            }
            Decision::Go
        }
        Some(refusal) => {
            runs::end_wait_in(&tx, run, idx, &Outcome::Error(refusal.clone()), now_ms)?;
            settle_in(&tx, run, idx, &Settled::Released, now_ms)?;
            Decision::Refused(refusal)
        }
    };
    tx.commit()?;
    Ok(decision)
}

/// What a decision saw outside the database: the holding reservations read before the live
/// workers, and those workers.
#[derive(Clone, Debug, Default)]
pub(crate) struct Snapshot {
    pub(crate) before: Vec<ResKey>,
    pub(crate) live: Vec<LiveWorker>,
}

/// Why `caps` refuse another spawn of the flow now; `own` leaves a retried spawn's own
/// attempts out.
fn refusal(
    tx: &Connection,
    project: &str,
    flow: &str,
    caps: WorkerCaps,
    seen: &Snapshot,
    own: Option<(&str, usize)>,
    now_ms: u64,
) -> Result<Option<String>> {
    let (own_run, own_idx) = match own {
        Some((run, idx)) => (Some(run), Some(sql(idx)?)),
        None => (None, None),
    };
    let open: i64 = tx.query_row(
        &format!(
            "SELECT COUNT(*) FROM reservations r
             WHERE r.project = ?1 AND r.flow = ?2 AND {HOLDING}
               AND NOT (r.run_id IS ?3 AND r.idx IS ?4)"
        ),
        params![project, flow, own_run, own_idx],
        |row| row.get(0),
    )?;
    let open = usize::try_from(open).unwrap_or(usize::MAX);
    if let Some(cap) = caps.live {
        // Live workers, and agents bound since the snapshot: each once, by identity.
        let mut agents: BTreeSet<String> = seen
            .live
            .iter()
            .map(|worker| worker.agent.clone())
            .collect();
        for key in &seen.before {
            let bound: Option<Option<String>> = tx
                .query_row(
                    "SELECT agent FROM reservations
                     WHERE run_id = ?1 AND idx = ?2 AND attempt = ?3 AND state = 'bound'",
                    params![key.run, sql(key.idx)?, key.attempt],
                    |row| row.get(0),
                )
                .optional()?;
            match bound {
                Some(Some(agent)) => {
                    agents.insert(agent);
                }
                // Bound to an agent no outcome named: counted as one more.
                Some(None) => {
                    agents.insert(format!("{}:{}:{}", key.run, key.idx, key.attempt));
                }
                None => {}
            }
        }
        let live = agents.len();
        if live.saturating_add(open) >= usize::try_from(cap).unwrap_or(usize::MAX) {
            let spawning = if open > 0 {
                format!(" and is spawning {open}")
            } else {
                String::new()
            };
            return Ok(Some(format!(
                "the flow has {live} live workers{spawning}; limits(live_workers={cap})"
            )));
        }
    }
    if let Some(cap) = caps.per_day {
        let since = now_ms.saturating_sub(24 * 3_600_000);
        let spawned = runs::count_starts(tx, project, flow, Counter::Worker, since)?;
        let open = u64::try_from(open).unwrap_or(u64::MAX);
        if spawned.saturating_add(open) >= u64::from(cap) {
            let spawning = if open > 0 {
                format!(" and is spawning {open}")
            } else {
                String::new()
            };
            return Ok(Some(format!(
                "the flow spawned {spawned} workers in the last day{spawning}; limits(workers_per_day={cap})"
            )));
        }
    }
    Ok(None)
}

/// Binds each live worker no reservation is bound to, to the earliest holding open
/// reservation of the run that spawned it, and charges it: the spawn was cut off after its
/// worker started.
fn bind_visible(
    tx: &Connection,
    project: &str,
    flow: &str,
    live: &[LiveWorker],
    now_ms: u64,
) -> Result<()> {
    for worker in live {
        let known: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM reservations WHERE project = ?1 AND flow = ?2 AND agent = ?3)",
            params![project, flow, worker.agent],
            |row| row.get(0),
        )?;
        if known {
            continue;
        }
        let open: Option<(i64, i64)> = tx
            .query_row(
                &format!(
                    "SELECT r.idx, r.attempt FROM reservations r
                     WHERE r.run_id = ?1 AND {HOLDING} ORDER BY r.idx, r.attempt LIMIT 1"
                ),
                [&worker.run],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((idx, attempt)) = open {
            bind(tx, &worker.run, idx, attempt, Some(&worker.agent), now_ms)?;
        }
    }
    Ok(())
}

// ── Settling ──

/// Settles the open reservation of the spawn at `idx`, inside the caller's transaction.
/// Settling a reservation that is not open changes nothing.
pub(crate) fn settle_in(
    tx: &Connection,
    run: &str,
    idx: usize,
    settled: &Settled,
    now_ms: u64,
) -> Result<()> {
    let Some((attempt, state)) = current_attempt(tx, run, idx)? else {
        return Ok(());
    };
    if state != "open" {
        return Ok(());
    }
    match settled {
        Settled::Agent(agent) => bind(tx, run, sql(idx)?, attempt, agent.as_deref(), now_ms),
        Settled::Released => release(tx, run, sql(idx)?, attempt, now_ms),
    }
}

/// Settles a spawn whose run ended while it executed (its other writes are refused).
pub(crate) fn settle(
    db: &mut Connection,
    run: &str,
    idx: usize,
    settled: &Settled,
    now_ms: u64,
) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    settle_in(&tx, run, idx, settled, now_ms)?;
    tx.commit()?;
    Ok(())
}

/// Settles every open reservation of `run` (only the spawn at `idx`, when given) that nothing
/// executes any more: bound to a live worker of the run no reservation is bound to (it
/// started before a crash), else released.
pub(crate) fn reconcile_in(
    tx: &Connection,
    run: &str,
    idx: Option<usize>,
    live: &[LiveWorker],
    now_ms: u64,
) -> Result<()> {
    let (project, flow) = run_flow(tx, run)?;
    let mut statement = tx.prepare(
        "SELECT idx, attempt FROM reservations
         WHERE run_id = ?1 AND state = 'open' AND (?2 IS NULL OR idx = ?2) ORDER BY idx, attempt",
    )?;
    let open = statement
        .query_map(params![run, idx.map(sql).transpose()?], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (idx, attempt) in open {
        let mut agent = None;
        for worker in live.iter().filter(|worker| worker.run == run) {
            let known: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM reservations WHERE project = ?1 AND flow = ?2 AND agent = ?3)",
                params![project, flow, worker.agent],
                |row| row.get(0),
            )?;
            if !known {
                agent = Some(worker.agent.as_str());
                break;
            }
        }
        match agent {
            Some(agent) => bind(tx, run, idx, attempt, Some(agent), now_ms)?,
            None => release(tx, run, idx, attempt, now_ms)?,
        }
    }
    Ok(())
}

/// [`reconcile_in`] in its own transaction (an ended run's cleanup).
pub(crate) fn reconcile(
    db: &mut Connection,
    run: &str,
    live: &[LiveWorker],
    now_ms: u64,
) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    reconcile_in(&tx, run, None, live, now_ms)?;
    tx.commit()?;
    Ok(())
}

/// Whether `run` has open reservations (its end then needs a cleanup to settle them).
pub(crate) fn has_open(tx: &Connection, run: &str) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM reservations WHERE run_id = ?1 AND state = 'open')",
        [run],
        |row| row.get(0),
    )?)
}

/// Drops the open reservation of a spawn taken back before it executed.
pub(crate) fn drop_open(tx: &Connection, run: &str, idx: usize) -> Result<()> {
    tx.execute(
        "DELETE FROM reservations WHERE run_id = ?1 AND idx = ?2 AND state = 'open'",
        params![run, sql(idx)?],
    )?;
    Ok(())
}

/// Releases the open reservation of a spawn that never executed (its run ended first).
pub(crate) fn release_unexecuted(
    tx: &Connection,
    run: &str,
    idx: usize,
    now_ms: u64,
) -> Result<()> {
    settle_in(tx, run, idx, &Settled::Released, now_ms)
}

fn bind(
    tx: &Connection,
    run: &str,
    idx: i64,
    attempt: i64,
    agent: Option<&str>,
    now_ms: u64,
) -> Result<()> {
    let changed = tx.execute(
        "UPDATE reservations SET state = 'bound', agent = ?4, settled_ms = ?5
         WHERE run_id = ?1 AND idx = ?2 AND attempt = ?3 AND state = 'open'",
        params![run, idx, attempt, agent, ms(now_ms)],
    )?;
    if changed > 0 {
        // Charged once, when the worker is known to exist.
        let (project, flow) = run_flow(tx, run)?;
        runs::record_start(tx, &project, &flow, Counter::Worker, now_ms)?;
    }
    Ok(())
}

fn release(tx: &Connection, run: &str, idx: i64, attempt: i64, now_ms: u64) -> Result<()> {
    tx.execute(
        "UPDATE reservations SET state = 'released', settled_ms = ?4
         WHERE run_id = ?1 AND idx = ?2 AND attempt = ?3 AND state = 'open'",
        params![run, idx, attempt, ms(now_ms)],
    )?;
    Ok(())
}

/// The latest attempt of the spawn at `idx` and its state.
fn current_attempt(tx: &Connection, run: &str, idx: usize) -> Result<Option<(i64, String)>> {
    Ok(tx
        .query_row(
            "SELECT attempt, state FROM reservations WHERE run_id = ?1 AND idx = ?2
             ORDER BY attempt DESC LIMIT 1",
            params![run, sql(idx)?],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

fn open_attempt(
    tx: &Connection,
    run: &str,
    idx: usize,
    attempt: i64,
    project: &str,
    flow: &str,
    now_ms: u64,
) -> Result<()> {
    tx.execute(
        "INSERT INTO reservations (run_id, idx, attempt, project, flow, state, created_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, 'open', ?6)",
        params![run, sql(idx)?, attempt, project, flow, ms(now_ms)],
    )?;
    Ok(())
}

fn run_flow(tx: &Connection, run: &str) -> Result<(String, String)> {
    tx.query_row(
        "SELECT project, flow FROM runs WHERE id = ?1",
        [run],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .optional()?
    .with_context(|| format!("run {run} does not exist"))
}

/// The run's status, for callers that settle only ended runs.
pub(crate) fn status(tx: &Connection, run: &str) -> Result<Option<RunStatus>> {
    let status: Option<String> = tx
        .query_row("SELECT status FROM runs WHERE id = ?1", [run], |row| {
            row.get(0)
        })
        .optional()?;
    Ok(status.as_deref().and_then(RunStatus::parse))
}

fn sql(idx: usize) -> Result<i64> {
    Ok(i64::try_from(idx)?)
}

fn ms(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

#[cfg(test)]
#[path = "capacity_tests.rs"]
mod tests;
