//! Typed access to the engine's tables in `flows.sqlite3`: sources, runs, journal, waits,
//! run log, event read positions, triggers of removed runs and start counters. `flows::store`
//! owns the schema and opening; the Inbox (`flows::decisions`, M4) owns `decisions`.
//!
//! Plain functions over a [`Connection`]: no policy, no engine state. Multi-statement writes run
//! in one immediate transaction so a crash never leaves half a step. The engine loop (wave 2)
//! decides when to call them; these only keep the rows consistent (one call in flight per run,
//! no writes to finished runs).

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, ErrorCode, OptionalExtension, Row, TransactionBehavior, params};
use serde_json::Value as Json;

use super::MAX_VALUE_BYTES;
use super::capacity::{self, Settled};
use super::evaluate::{Place, Sources, larger_than, too_large_message};
use super::host::{FailedRun, LiveWorker};
use crate::digest::sha256_hex;
use crate::flows::api::call::Call;
use crate::flows::events::Outbox;
use crate::flows::store::{FlowMode, JournalState, Outcome, RunStatus, RunTrigger, WaitSpec};

// ── Sources ────────────────────────────────────────────────────────────

/// Stores a flow file's text by content hash (idempotent) and returns the hash.
pub(crate) fn put_source(
    db: &Connection,
    project: &str,
    path: &str,
    text: &str,
    now_ms: u64,
) -> Result<String> {
    let hash = sha256_hex(text);
    db.execute(
        "INSERT OR IGNORE INTO sources (hash, project, path, text, created_ms) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![hash, project, path, text, ms(now_ms)],
    )
    .context("storing flow source")?;
    Ok(hash)
}

pub(crate) fn load_source(db: &Connection, hash: &str) -> Result<Option<String>> {
    db.query_row("SELECT text FROM sources WHERE hash = ?1", [hash], |row| {
        row.get(0)
    })
    .optional()
    .context("reading flow source")
}

/// The files a run pinned, by path, and the entry's path (`<flow>.star`), for replay.
pub(crate) fn run_sources(db: &Connection, run: &RunRow) -> Result<(String, Sources)> {
    let entry = format!("{}.star", run.flow);
    let mut sources = Sources::new();
    let text = load_source(db, &run.entry)?
        .with_context(|| format!("run {} pins a missing source {}", run.id, run.entry))?;
    sources.insert(entry.clone(), text);
    for (path, hash) in &run.loads {
        let text = load_source(db, hash)?
            .with_context(|| format!("run {} pins a missing source {hash} for {path}", run.id))?;
        sources.insert(path.clone(), text);
    }
    Ok((entry, sources))
}

// ── Runs ───────────────────────────────────────────────────────────────

/// A run to create. `id` comes from [`new_run_id`]; `entry` and `loads` are source hashes
/// already stored with [`put_source`].
#[derive(Clone, Debug)]
pub(crate) struct NewRun {
    pub(crate) id: String,
    pub(crate) project: String,
    pub(crate) flow: String,
    pub(crate) entry: String,
    pub(crate) loads: BTreeMap<String, String>,
    pub(crate) inputs: Json,
    pub(crate) trigger: RunTrigger,
    pub(crate) key: Option<String>,
    pub(crate) subject: Option<Json>,
    pub(crate) mode: FlowMode,
    pub(crate) parent: Option<String>,
    pub(crate) depth: u32,
    pub(crate) now_ms: u64,
}

/// A run row, decoded.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RunRow {
    pub(crate) id: String,
    pub(crate) project: String,
    pub(crate) flow: String,
    pub(crate) entry: String,
    pub(crate) loads: BTreeMap<String, String>,
    pub(crate) inputs: Json,
    pub(crate) trigger: RunTrigger,
    pub(crate) key: Option<String>,
    pub(crate) subject: Option<Json>,
    pub(crate) mode: FlowMode,
    pub(crate) status: RunStatus,
    pub(crate) agent_override: Option<Json>,
    pub(crate) parent: Option<String>,
    pub(crate) depth: u32,
    pub(crate) result: Option<Json>,
    pub(crate) error: Option<String>,
    pub(crate) evaluations: u64,
    pub(crate) started_ms: u64,
    pub(crate) updated_ms: u64,
    pub(crate) finished_ms: Option<u64>,
}

/// The outcome of [`create_run`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Created {
    Run,
    /// A live run of the same flow already holds the key value.
    KeyHeld {
        run: String,
    },
    /// Another run (live or finished) already has this id: create again with a new
    /// [`new_run_id`]. Ids are 32 random bits, so among ~100k stored runs a collision happens.
    IdTaken,
}

/// A short random run id (`runs.id`): 8 hex digits.
pub(crate) fn new_run_id() -> String {
    format!("{:08x}", rand::random::<u32>())
}

/// Creates a run as `running`. The live-key index refuses a second live run with the same key;
/// the reply then names the run holding it. The engine admits runs with [`admit_run`].
#[cfg(test)]
pub(crate) fn create_run(db: &mut Connection, run: &NewRun) -> Result<Created> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let created = insert_run(&tx, run)?;
    if created == Created::Run {
        tx.commit()?;
    }
    Ok(created)
}

/// What [`admit_run`] holds a new run against, read in the same transaction as the insert so
/// concurrent starts cannot pass a cap together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Caps {
    /// Live runs of the flow at most.
    pub(crate) live_runs: u32,
    /// Starts of the flow in the minute before `now_ms` at most.
    pub(crate) runs_per_minute: u32,
}

/// The outcome of [`admit_run`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Admitted {
    Created(Created),
    /// The flow already has `live` live runs.
    LiveCap {
        live: u64,
    },
    /// The flow started `started` runs in the last minute.
    RateLimited {
        started: u64,
    },
    /// An event-triggered run of this flow for the same event exists (the event was read
    /// again after a restart before its position was saved).
    Duplicate {
        run: String,
    },
    /// The same, but that run was removed since.
    DuplicateRemoved,
}

/// Creates a run within the flow's caps and counts its start, in one transaction: the live
/// and per-minute counts, the duplicate-event check, the insert and the start counter.
pub(crate) fn admit_run(db: &mut Connection, run: &NewRun, caps: Caps) -> Result<Admitted> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // One run per event and per schedule firing: a start retried after a crash (or a
    // failed position or mark save) finds the earlier one.
    let earlier = match &run.trigger {
        RunTrigger::Event { outbox, seq, .. } => tx
            .query_row(
                "SELECT id FROM runs WHERE project = ?1 AND flow = ?2
                   AND json_extract(trigger, '$.type') = 'event'
                   AND json_extract(trigger, '$.outbox') = ?3
                   AND json_extract(trigger, '$.seq') = ?4",
                params![run.project, run.flow, outbox.as_str(), seq],
                |row| row.get::<_, String>(0),
            )
            .optional()?,
        RunTrigger::Schedule { at_ms } => tx
            .query_row(
                "SELECT id FROM runs WHERE project = ?1 AND flow = ?2
                   AND json_extract(trigger, '$.type') = 'schedule'
                   AND json_extract(trigger, '$.at_ms') = ?3",
                params![run.project, run.flow, ms(*at_ms)],
                |row| row.get::<_, String>(0),
            )
            .optional()?,
        RunTrigger::Start { .. } => None,
    };
    if let Some(earlier) = earlier {
        return Ok(Admitted::Duplicate { run: earlier });
    }
    if has_fired(&tx, run)? {
        return Ok(Admitted::DuplicateRemoved);
    }
    // A held key is the contracted 409 naming its holder, whatever the caps say: a start
    // that could never run while the holder lives is not a limit to wait out.
    if let Some(key) = &run.key
        && let Some(holder) = tx
            .query_row(
                &format!(
                    "SELECT id FROM runs WHERE project = ?1 AND flow = ?2 AND key = ?3 AND {LIVE}"
                ),
                params![run.project, run.flow, key],
                |row| row.get::<_, String>(0),
            )
            .optional()?
    {
        return Ok(Admitted::Created(Created::KeyHeld { run: holder }));
    }
    let live: i64 = tx.query_row(
        &format!("SELECT COUNT(*) FROM runs WHERE project = ?1 AND flow = ?2 AND {LIVE}"),
        params![run.project, run.flow],
        |row| row.get(0),
    )?;
    let live = unms(live);
    if live >= u64::from(caps.live_runs) {
        return Ok(Admitted::LiveCap { live });
    }
    let started = count_starts(
        &tx,
        &run.project,
        &run.flow,
        Counter::Run,
        run.now_ms.saturating_sub(60_000),
    )?;
    if started >= u64::from(caps.runs_per_minute) {
        return Ok(Admitted::RateLimited { started });
    }
    let created = insert_run(&tx, run)?;
    if created == Created::Run {
        record_start(&tx, &run.project, &run.flow, Counter::Run, run.now_ms)?;
        tx.commit()?;
    }
    Ok(Admitted::Created(created))
}

/// Inserts a run row inside the caller's transaction; the caller commits on `Created::Run`.
fn insert_run(tx: &Connection, run: &NewRun) -> Result<Created> {
    let inserted = tx.execute(
        "INSERT INTO runs (id, project, flow, entry, loads, inputs, trigger, key, subject,
                           mode, status, parent, depth, started_ms, updated_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?14)",
        params![
            run.id,
            run.project,
            run.flow,
            run.entry,
            serde_json::to_string(&run.loads)?,
            serde_json::to_string(&run.inputs)?,
            serde_json::to_string(&run.trigger)?,
            run.key,
            run.subject
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?,
            run.mode.as_str(),
            RunStatus::Running.as_str(),
            run.parent,
            run.depth,
            ms(run.now_ms),
        ],
    );
    match inserted {
        Ok(_) => Ok(Created::Run),
        Err(error) if is_constraint(&error, rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY) => {
            Ok(Created::IdTaken)
        }
        Err(error)
            if is_constraint(&error, rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE)
                && run.key.is_some() =>
        {
            let holder = tx
                .query_row(
                    &format!(
                        "SELECT id FROM runs WHERE project = ?1 AND flow = ?2 AND key = ?3 AND {LIVE}"
                    ),
                    params![run.project, run.flow, run.key],
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            match holder {
                Some(holder) => Ok(Created::KeyHeld { run: holder }),
                None => Err(error).context("creating run"),
            }
        }
        Err(error) => Err(error).context("creating run"),
    }
}

/// Live statuses, as SQL (the same set as `RunStatus::is_live` and the schema's indexes).
const LIVE: &str = "status NOT IN ('done', 'failed', 'cancelled')";

/// Guard for writes to a run's rows, with the run id as `?1`. A step can outlive its run (the
/// user cancels while a call executes), so every write checks liveness in the same statement or
/// transaction instead of trusting an earlier read.
const RUN_IS_LIVE: &str =
    "EXISTS (SELECT 1 FROM runs WHERE id = ?1 AND status NOT IN ('done', 'failed', 'cancelled'))";

fn is_live(db: &Connection, run: &str) -> Result<bool> {
    Ok(db.query_row(&format!("SELECT {RUN_IS_LIVE}"), [run], |row| row.get(0))?)
}

/// Fails unless the run exists and is live.
pub(super) fn require_live(db: &Connection, run: &str) -> Result<()> {
    if !is_live(db, run)? {
        bail!("run {run} is not live");
    }
    Ok(())
}

const RUN_COLUMNS: &str = "id, project, flow, entry, loads, inputs, trigger, key, subject, mode, \
     status, agent_override, parent, depth, result, error, evaluations, started_ms, updated_ms, finished_ms";

pub(crate) fn load_run(db: &Connection, id: &str) -> Result<Option<RunRow>> {
    let row = db
        .query_row(
            &format!("SELECT {RUN_COLUMNS} FROM runs WHERE id = ?1"),
            [id],
            RawRun::read,
        )
        .optional()
        .context("reading run")?;
    row.map(RawRun::decode).transpose()
}

/// The live runs, as [`list_live_runs`] read them.
#[derive(Debug, Default)]
pub(crate) struct LiveRuns {
    /// Oldest first.
    pub(crate) runs: Vec<RunRow>,
    /// Runs whose row does not decode, by id with the reason: the engine fails each of them
    /// rather than resuming none.
    pub(crate) broken: Vec<(String, String)>,
}

/// Every live run, oldest first: what the engine resumes after a restart. A malformed row is
/// reported in `broken` and does not hide the others.
pub(crate) fn list_live_runs(db: &Connection) -> Result<LiveRuns> {
    let mut statement = db.prepare(&format!(
        "SELECT {RUN_COLUMNS} FROM runs WHERE {LIVE} ORDER BY started_ms, id"
    ))?;
    let rows = statement
        .query_map([], |row| Ok((row.get::<_, String>(0)?, RawRun::read(row))))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .context("listing live runs")?;
    let mut live = LiveRuns::default();
    for (id, raw) in rows {
        match raw.map_err(anyhow::Error::from).and_then(RawRun::decode) {
            Ok(run) => live.runs.push(run),
            Err(error) => live.broken.push((id, format!("{error:#}"))),
        }
    }
    Ok(live)
}

/// Moves a live run to another live status (`running`, `waiting`, `needs_you`, `uncertain`).
/// Finished runs stay finished.
pub(crate) fn set_status(db: &Connection, run: &str, status: RunStatus, now_ms: u64) -> Result<()> {
    if !status.is_live() {
        bail!(
            "{} is a final status; finish the run instead",
            status.as_str()
        );
    }
    let changed = db.execute(
        &format!("UPDATE runs SET status = ?2, updated_ms = ?3 WHERE id = ?1 AND {LIVE}"),
        params![run, status.as_str(), ms(now_ms)],
    )?;
    if changed == 0 {
        bail!("run {run} is not live");
    }
    Ok(())
}

/// How a run ended.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Finish {
    Done(Json),
    Failed(String),
    Cancelled(String),
}

/// Where a run's end comes from, for the worker reservations it settles (`capacity`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Settle {
    /// From outside the run's lane (a cancel): a spawn may still be executing, so its
    /// reservation stays open until the lane records the spawn or the cleanup settles it.
    Outside,
    /// From the run's lane: nothing of the run executes. `unexecuted` is a call journaled but
    /// never executed (a guard failed right before it): its reservation is released.
    Lane { unexecuted: Option<usize> },
}

/// Ends a live run and drops its wait, in one transaction. A cancelled run's executor cleanup
/// is marked pending there (`store::add_cleanup`), and so is any run's whose spawns still hold
/// open reservations: the cleanup binds or releases them, and a crash leaves it to recovery.
pub(crate) fn finish_run(
    db: &mut Connection,
    run: &str,
    finish: &Finish,
    settle: Settle,
    now_ms: u64,
) -> Result<()> {
    let (status, result, error) = match finish {
        Finish::Done(value) => (RunStatus::Done, Some(serde_json::to_string(value)?), None),
        Finish::Failed(error) => (RunStatus::Failed, None, Some(error.as_str())),
        Finish::Cancelled(error) => (RunStatus::Cancelled, None, Some(error.as_str())),
    };
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let changed = tx.execute(
        &format!(
            "UPDATE runs SET status = ?2, result = ?3, error = ?4, updated_ms = ?5, finished_ms = ?5
             WHERE id = ?1 AND {LIVE}"
        ),
        params![run, status.as_str(), result, error, ms(now_ms)],
    )?;
    if changed == 0 {
        bail!("run {run} is not live");
    }
    if let Settle::Lane {
        unexecuted: Some(idx),
    } = settle
    {
        capacity::release_unexecuted(&tx, run, idx, now_ms)?;
    }
    tx.execute("DELETE FROM waits WHERE run = ?1", [run])?;
    if matches!(finish, Finish::Cancelled(_))
        || capacity::has_open(&tx, run)?
        || has_open_decision(&tx, run)?
    {
        crate::flows::store::add_cleanup(&tx, run, now_ms)?;
    }
    tx.commit()?;
    Ok(())
}

/// [`finish_run`], then what the user must hear about it: a failure, unless the run's parent
/// is live and reads the result itself. Columns only, so a run whose row does not decode is
/// reported too. The run has ended even when that read fails, so its failure is only logged.
pub(super) fn end_run(
    db: &mut Connection,
    run: &str,
    finish: &Finish,
    settle: Settle,
    now_ms: u64,
) -> Result<Option<FailedRun>> {
    finish_run(db, run, finish, settle, now_ms)?;
    let Finish::Failed(error) = finish else {
        return Ok(None);
    };
    let read = db
        .query_row(
            &format!(
                "SELECT project, flow, subject, mode FROM runs AS ended WHERE id = ?1
                 AND NOT EXISTS (SELECT 1 FROM runs WHERE id = ended.parent AND {LIVE})"
            ),
            [run],
            |row| {
                let subject: Option<String> = row.get(2)?;
                let mode: String = row.get(3)?;
                Ok(FailedRun {
                    project: row.get(0)?,
                    run: run.to_owned(),
                    flow: row.get(1)?,
                    subject: subject.and_then(|text| serde_json::from_str(&text).ok()),
                    error: error.clone(),
                    dry_run: mode == FlowMode::DryRun.as_str(),
                })
            },
        )
        .optional();
    Ok(read.unwrap_or_else(|error| {
        tracing::warn!(run, "reading a failed run to report it: {error:#}");
        None
    }))
}

/// Why [`remove_runs`] keeps a run, worded to follow the run's name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Kept {
    Live,
    /// Its cleanup is pending: deleting the run would drop that mark and leave its tasks and
    /// questions open.
    CleaningUp,
    /// The run that started it is live, and its `run.wait` reads this run's row.
    ParentLive(String),
}

impl std::fmt::Display for Kept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Kept::Live => f.write_str("is still running"),
            Kept::CleaningUp => f.write_str("is still cleaning up"),
            Kept::ParentLive(parent) => {
                write!(f, "is still needed: run {parent} may still read its result")
            }
        }
    }
}

/// What [`remove_runs`] did, each run once in the order asked; unknown ids are in neither list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Removal {
    pub(crate) removed: Vec<String>,
    pub(crate) kept: Vec<(String, Kept)>,
    /// Runs that stay but lost their removed parent: their rows changed.
    pub(crate) detached: Vec<String>,
}

/// Deletes the ended runs among `ids` in one transaction, except those that must stay
/// ([`Kept`]). Journal, log and reservations go with the row; decisions stay without a run, and
/// start counters stay, so removing runs frees no limit. A trigger that may be read again stays
/// in `fired`, so removing its run does not start it a second time.
pub(crate) fn remove_runs(db: &mut Connection, ids: &[String]) -> Result<Removal> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut removal = Removal::default();
    let mut seen = BTreeSet::new();
    for id in ids.iter().filter(|id| seen.insert(*id)) {
        match removable(&tx, id)? {
            // Unknown, or removed before.
            None => {}
            Some(Err(kept)) => removal.kept.push((id.clone(), kept)),
            Some(Ok(())) => {
                keep_fired(&tx, id)?;
                // `runs.parent` has no delete action: the children outlive their parent.
                let children = tx
                    .prepare_cached("UPDATE runs SET parent = NULL WHERE parent = ?1 RETURNING id")?
                    .query_map([id], |row| row.get(0))?
                    .collect::<rusqlite::Result<Vec<String>>>()?;
                removal.detached.extend(children);
                tx.execute("DELETE FROM runs WHERE id = ?1", [id])
                    .with_context(|| format!("removing run {id}"))?;
                removal.removed.push(id.clone());
            }
        }
    }
    forget_passed(&tx)?;
    tx.commit()?;
    // A child may have gone later in the same batch.
    let gone: BTreeSet<&String> = removal.removed.iter().collect();
    removal.detached.retain(|id| !gone.contains(id));
    Ok(removal)
}

/// Whether `run` may be removed now; `None` when there is no such run. Reads columns only, so a
/// run whose row no longer decodes can go too.
fn removable(tx: &Connection, run: &str) -> Result<Option<Result<(), Kept>>> {
    let state: Option<(bool, bool, Option<String>)> = tx
        .query_row(
            &format!(
                "SELECT {LIVE}, EXISTS (SELECT 1 FROM cleanups WHERE run_id = ?1),
                        (SELECT p.id FROM runs p WHERE p.id = runs.parent AND p.{LIVE})
                 FROM runs WHERE id = ?1"
            ),
            [run],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    Ok(state.map(|state| match state {
        (true, _, _) => Err(Kept::Live),
        (_, true, _) => Err(Kept::CleaningUp),
        (_, _, Some(parent)) => Err(Kept::ParentLive(parent)),
        _ => Ok(()),
    }))
}

/// Whether a question of `run` is still open: its withdrawal is owed once the run ends.
fn has_open_decision(tx: &Connection, run: &str) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM decisions WHERE run = ?1 AND state = 'open')",
        [run],
        |row| row.get(0),
    )?)
}

/// Clears an ended run's pending cleanup once its decisions are withdrawn, unless it still
/// holds open reservations.
pub(crate) fn clear_withdrawn(db: &Connection, run: &str) -> Result<()> {
    if !capacity::has_open(db, run)?
        && let Some(generation) = crate::flows::store::pending_cleanup(db, run)?
    {
        crate::flows::store::finish_cleanup(db, run, generation)?;
    }
    Ok(())
}

/// Counts one evaluation of a run (`runs.evaluations`).
pub(crate) fn count_evaluation(db: &Connection, run: &str, now_ms: u64) -> Result<()> {
    let changed = db.execute(
        &format!(
            "UPDATE runs SET evaluations = evaluations + 1, updated_ms = ?2 WHERE id = ?1 AND {LIVE}"
        ),
        params![run, ms(now_ms)],
    )?;
    if changed == 0 {
        bail!("run {run} is not live");
    }
    Ok(())
}

/// Replaces a live run's agent override (`run reassign`); `None` clears it.
pub(crate) fn set_agent_override(
    db: &Connection,
    run: &str,
    agent: Option<&Json>,
    now_ms: u64,
) -> Result<()> {
    let changed = db.execute(
        &format!("UPDATE runs SET agent_override = ?2, updated_ms = ?3 WHERE id = ?1 AND {LIVE}"),
        params![
            run,
            agent.map(serde_json::to_string).transpose()?,
            ms(now_ms)
        ],
    )?;
    if changed == 0 {
        bail!("run {run} is not live");
    }
    Ok(())
}

/// The ids of every live run, oldest first: what the engine wakes after a restart and on its
/// periodic re-check.
pub(crate) fn live_run_ids(db: &Connection) -> Result<Vec<String>> {
    let mut statement = db.prepare(&format!(
        "SELECT id FROM runs WHERE {LIVE} ORDER BY started_ms, id"
    ))?;
    let ids = statement
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(ids)
}

/// Which runs [`list_runs`] returns. Every filter is optional.
#[derive(Clone, Debug, Default)]
pub(crate) struct RunFilter {
    pub(crate) project: Option<String>,
    pub(crate) flow: Option<String>,
    pub(crate) live: bool,
    pub(crate) limit: usize,
}

/// Runs matching `filter`, newest first, at most `filter.limit`. Malformed rows are skipped
/// (the engine fails them when it next reads them).
pub(crate) fn list_runs(db: &Connection, filter: &RunFilter) -> Result<Vec<RunRow>> {
    let live = if filter.live { LIVE } else { "1" };
    let mut statement = db.prepare(&format!(
        "SELECT {RUN_COLUMNS} FROM runs
         WHERE (?1 IS NULL OR project = ?1) AND (?2 IS NULL OR flow = ?2) AND {live}
         ORDER BY started_ms DESC, id LIMIT ?3"
    ))?;
    let rows = statement
        .query_map(
            params![
                filter.project,
                filter.flow,
                i64::try_from(filter.limit).unwrap_or(i64::MAX)
            ],
            RawRun::read,
        )?
        .collect::<rusqlite::Result<Vec<_>>>()
        .context("listing runs")?;
    Ok(rows
        .into_iter()
        .filter_map(|raw| raw.decode().ok())
        .collect())
}

/// Run columns as stored, read inside the row callback and decoded outside it.
struct RawRun {
    id: String,
    project: String,
    flow: String,
    entry: String,
    loads: String,
    inputs: String,
    trigger: String,
    key: Option<String>,
    subject: Option<String>,
    mode: String,
    status: String,
    agent_override: Option<String>,
    parent: Option<String>,
    depth: i64,
    result: Option<String>,
    error: Option<String>,
    evaluations: i64,
    started_ms: i64,
    updated_ms: i64,
    finished_ms: Option<i64>,
}

impl RawRun {
    fn read(row: &Row) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            project: row.get(1)?,
            flow: row.get(2)?,
            entry: row.get(3)?,
            loads: row.get(4)?,
            inputs: row.get(5)?,
            trigger: row.get(6)?,
            key: row.get(7)?,
            subject: row.get(8)?,
            mode: row.get(9)?,
            status: row.get(10)?,
            agent_override: row.get(11)?,
            parent: row.get(12)?,
            depth: row.get(13)?,
            result: row.get(14)?,
            error: row.get(15)?,
            evaluations: row.get(16)?,
            started_ms: row.get(17)?,
            updated_ms: row.get(18)?,
            finished_ms: row.get(19)?,
        })
    }

    fn decode(self) -> Result<RunRow> {
        let id = self.id;
        let context = |what: &str| format!("run {id}: malformed {what}");
        Ok(RunRow {
            project: self.project,
            flow: self.flow,
            entry: self.entry,
            loads: serde_json::from_str(&self.loads).with_context(|| context("loads"))?,
            inputs: serde_json::from_str(&self.inputs).with_context(|| context("inputs"))?,
            trigger: serde_json::from_str(&self.trigger).with_context(|| context("trigger"))?,
            key: self.key,
            subject: json_opt(self.subject.as_deref()).with_context(|| context("subject"))?,
            mode: FlowMode::parse(&self.mode).with_context(|| context("mode"))?,
            status: RunStatus::parse(&self.status).with_context(|| context("status"))?,
            agent_override: json_opt(self.agent_override.as_deref())
                .with_context(|| context("agent override"))?,
            parent: self.parent,
            depth: u32::try_from(self.depth).with_context(|| context("depth"))?,
            result: json_opt(self.result.as_deref()).with_context(|| context("result"))?,
            error: self.error,
            evaluations: u64::try_from(self.evaluations).unwrap_or_default(),
            started_ms: unms(self.started_ms),
            updated_ms: unms(self.updated_ms),
            finished_ms: self.finished_ms.map(unms),
            id,
        })
    }
}

// ── Journal ────────────────────────────────────────────────────────────

/// One journaled call. `outcome` is set once `finished`; a `started` entry without one is a call
/// that may or may not have happened (a crash mid-call): the run is uncertain.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct JournalEntry {
    pub(crate) idx: usize,
    pub(crate) call: Call,
    pub(crate) state: JournalState,
    pub(crate) outcome: Option<Outcome>,
    /// Where the call is; a call journaled before files were recorded has the entry's line.
    pub(crate) place: Option<Place>,
    pub(crate) started_ms: u64,
    pub(crate) finished_ms: Option<u64>,
}

pub(crate) fn load_journal(db: &Connection, run: &str) -> Result<Vec<JournalEntry>> {
    let mut statement = db.prepare(&format!(
        "SELECT {JOURNAL_COLUMNS} FROM journal WHERE run = ?1 ORDER BY idx"
    ))?;
    let rows = statement
        .query_map([run], RawEntry::read)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .context("reading journal")?;
    let mut entries = Vec::with_capacity(rows.len());
    for raw in rows {
        let entry = raw.decode(run)?;
        if entry.idx != entries.len() {
            bail!("run {run}: journal has a gap before entry {}", entry.idx);
        }
        entries.push(entry);
    }
    Ok(entries)
}

/// The run's last journal entry, without reading the rest: what a parked or crashed run
/// resumes from.
pub(crate) fn last_entry(db: &Connection, run: &str) -> Result<Option<JournalEntry>> {
    let raw = db
        .query_row(
            &format!(
                "SELECT {JOURNAL_COLUMNS} FROM journal WHERE run = ?1 ORDER BY idx DESC LIMIT 1"
            ),
            [run],
            RawEntry::read,
        )
        .optional()
        .context("reading journal")?;
    raw.map(|raw| raw.decode(run)).transpose()
}

const JOURNAL_COLUMNS: &str =
    "idx, name, args, state, outcome, path, line, started_ms, finished_ms";

/// Journal columns as stored.
struct RawEntry {
    idx: i64,
    name: String,
    args: String,
    state: String,
    outcome: Option<String>,
    path: Option<String>,
    line: Option<i64>,
    started_ms: i64,
    finished_ms: Option<i64>,
}

impl RawEntry {
    fn read(row: &Row) -> rusqlite::Result<Self> {
        Ok(Self {
            idx: row.get(0)?,
            name: row.get(1)?,
            args: row.get(2)?,
            state: row.get(3)?,
            outcome: row.get(4)?,
            path: row.get(5)?,
            line: row.get(6)?,
            started_ms: row.get(7)?,
            finished_ms: row.get(8)?,
        })
    }

    fn decode(self, run: &str) -> Result<JournalEntry> {
        let idx = self.idx;
        let context = || format!("run {run}: malformed journal entry {idx}");
        Ok(JournalEntry {
            idx: usize::try_from(idx).with_context(context)?,
            call: Call {
                name: self.name,
                args: serde_json::from_str(&self.args).with_context(context)?,
            },
            state: JournalState::parse(&self.state).with_context(context)?,
            outcome: self
                .outcome
                .map(|outcome| serde_json::from_str(&outcome))
                .transpose()
                .with_context(context)?,
            place: self
                .line
                .and_then(|line| u32::try_from(line).ok())
                .map(|line| Place {
                    path: self.path.unwrap_or_default(),
                    line,
                }),
            started_ms: unms(self.started_ms),
            finished_ms: self.finished_ms.map(unms),
        })
    }
}

/// Records a call as started before it executes. `idx` must be the next position, and the
/// previous call must have an outcome: one call is in flight per run. Arguments past
/// `MAX_VALUE_BYTES` are refused (evaluation already raises at such a call).
pub(crate) fn record_started(
    db: &mut Connection,
    run: &str,
    idx: usize,
    call: &Call,
    place: Option<&Place>,
    now_ms: u64,
) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    insert_started(&tx, run, idx, call, place, now_ms)?;
    tx.commit()?;
    Ok(())
}

/// Inserts the `started` row inside the caller's transaction (a spawn's capacity decision).
pub(super) fn insert_started(
    tx: &Connection,
    run: &str,
    idx: usize,
    call: &Call,
    place: Option<&Place>,
    now_ms: u64,
) -> Result<()> {
    if larger_than(&call.args, MAX_VALUE_BYTES) {
        bail!(
            "run {run}: call {idx} ({}) has {}",
            call.name,
            too_large_message("arguments")
        );
    }
    require_live(tx, run)?;
    let (count, in_flight): (i64, i64) = tx.query_row(
        "SELECT COUNT(*), COUNT(*) FILTER (WHERE state = 'started') FROM journal WHERE run = ?1",
        [run],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if in_flight > 0 {
        bail!("run {run} already has a call in flight");
    }
    if usize::try_from(count).ok() != Some(idx) {
        bail!("run {run}: call {idx} is not the next journal position ({count})");
    }
    tx.execute(
        "INSERT INTO journal (run, idx, name, args, state, path, line, started_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            run,
            i64::try_from(idx)?,
            call.name,
            serde_json::to_string(&call.args)?,
            JournalState::Started.as_str(),
            place
                .map(|place| place.path.as_str())
                .filter(|path| !path.is_empty()),
            place.map(|place| place.line),
            ms(now_ms),
        ],
    )?;
    Ok(())
}

/// The `effect` of an uncertain call's decision wait, which tells it from a call's own wait.
pub(crate) const UNCERTAIN_EFFECT: &str = "uncertain";

/// Takes back the call journaled `started` at `idx` that never executed (its guards could not
/// be read), so the next step dispatches it anew; a spawn's open reservation goes with it.
/// Only the last entry, of a live run.
pub(crate) fn unstart(db: &mut Connection, run: &str, idx: usize) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    require_live(&tx, run)?;
    let deleted = tx.execute(
        "DELETE FROM journal WHERE run = ?1 AND idx = ?2 AND state = 'started'
           AND idx = (SELECT MAX(idx) FROM journal WHERE run = ?1)",
        params![run, i64::try_from(idx)?],
    )?;
    if deleted == 0 {
        bail!("run {run}: call {idx} is not the last call in flight");
    }
    capacity::drop_open(&tx, run, idx)?;
    tx.commit()?;
    Ok(())
}

/// Records the outcome of the call in flight at `idx`. A value past `MAX_VALUE_BYTES` is
/// recorded as an error the flow sees at the call (executor results are summaries; a larger
/// one would make every later step's request grow), so replay stays deterministic.
pub(crate) fn record_finished(
    db: &Connection,
    run: &str,
    idx: usize,
    outcome: &Outcome,
    now_ms: u64,
) -> Result<()> {
    let capped;
    let outcome = if larger_than(outcome, MAX_VALUE_BYTES) {
        capped = Outcome::Error(too_large_message("the result"));
        &capped
    } else {
        outcome
    };
    settle(
        db,
        run,
        idx,
        JournalState::Finished,
        Some(&serde_json::to_string(outcome)?),
        now_ms,
    )
}

/// Marks the call in flight at `idx` as skipped by the user (an uncertain call); replay
/// raises "skipped by the user" there.
pub(crate) fn record_skipped(db: &Connection, run: &str, idx: usize, now_ms: u64) -> Result<()> {
    settle(db, run, idx, JournalState::Skipped, None, now_ms)
}

fn settle(
    db: &Connection,
    run: &str,
    idx: usize,
    state: JournalState,
    outcome: Option<&str>,
    now_ms: u64,
) -> Result<()> {
    let changed = db.execute(
        &format!(
            "UPDATE journal SET state = ?3, outcome = ?4, finished_ms = ?5
             WHERE run = ?1 AND idx = ?2 AND state = 'started' AND {RUN_IS_LIVE}"
        ),
        params![
            run,
            i64::try_from(idx)?,
            state.as_str(),
            outcome,
            ms(now_ms)
        ],
    )?;
    if changed == 0 {
        // Only the message depends on this read; the update above already refused.
        require_live(db, run)?;
        bail!("run {run}: call {idx} is not in flight");
    }
    Ok(())
}

// ── Step writes ────────────────────────────────────────────────────────
//
// What one step changes together, each in one transaction: a crash never leaves a wait
// without its status, an outcome without its wait cleared, or a spawn without its
// reservation settled (`capacity`).

/// Records the outcome of the call in flight at `idx`; for a `spawn` (a real run's
/// `worker.spawn`) the outcome settles its reservation: a worker binds it, an error releases it.
pub(crate) fn record_outcome(
    db: &mut Connection,
    run: &str,
    idx: usize,
    outcome: &Outcome,
    spawn: bool,
    now_ms: u64,
) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    record_finished(&tx, run, idx, outcome, now_ms)?;
    if spawn {
        capacity::settle_in(&tx, run, idx, &Settled::from_outcome(outcome), now_ms)?;
    }
    tx.commit()?;
    Ok(())
}

/// Parks the run on `wait` with `status` (`waiting`, `needs_you`); a `spawn` that waits has
/// started its worker (the wait's effect), which binds its reservation.
pub(crate) fn park(
    db: &mut Connection,
    run: &str,
    wait: &Wait,
    status: RunStatus,
    spawn: bool,
    now_ms: u64,
) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    park_wait(&tx, run, wait)?;
    set_status(&tx, run, status, now_ms)?;
    if spawn {
        capacity::settle_in(
            &tx,
            run,
            wait.idx,
            &Settled::from_effect(&wait.effect),
            now_ms,
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// A parked call's wait ended with `outcome`: recorded, the wait dropped, the run running.
pub(crate) fn end_wait(
    db: &mut Connection,
    run: &str,
    idx: usize,
    outcome: &Outcome,
    now_ms: u64,
) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    end_wait_in(&tx, run, idx, outcome, now_ms)?;
    tx.commit()?;
    Ok(())
}

/// [`end_wait`] inside the caller's transaction (a refused retry's capacity decision).
pub(super) fn end_wait_in(
    tx: &Connection,
    run: &str,
    idx: usize,
    outcome: &Outcome,
    now_ms: u64,
) -> Result<()> {
    record_finished(tx, run, idx, outcome, now_ms)?;
    clear_wait(tx, run)?;
    set_status(tx, run, RunStatus::Running, now_ms)?;
    Ok(())
}

/// The uncertain call at `idx` skipped by the user, its decision wait dropped, the run running.
/// A skipped spawn's open reservation settles by `live` (the flow's live workers, read under
/// its capacity lock): bound to the run's unbound live worker, else released.
pub(crate) fn skip_call(
    db: &mut Connection,
    run: &str,
    idx: usize,
    live: &[LiveWorker],
    now_ms: u64,
) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    record_skipped(&tx, run, idx, now_ms)?;
    clear_wait(&tx, run)?;
    set_status(&tx, run, RunStatus::Running, now_ms)?;
    capacity::reconcile_in(&tx, run, Some(idx), live, now_ms)?;
    tx.commit()?;
    Ok(())
}

/// Back to `running` without a wait (a retried uncertain call, or a wait or status a crash
/// left after the outcome).
pub(crate) fn reopen(db: &mut Connection, run: &str, now_ms: u64) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    clear_wait(&tx, run)?;
    set_status(&tx, run, RunStatus::Running, now_ms)?;
    tx.commit()?;
    Ok(())
}

// ── Waits ──────────────────────────────────────────────────────────────

/// What a parked run waits on (`waits`): the journal position of the waiting call, the
/// condition, and the effect already done (so a restart does not repeat it).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Wait {
    pub(crate) idx: usize,
    pub(crate) spec: WaitSpec,
    pub(crate) effect: Json,
    pub(crate) deadline_ms: Option<u64>,
    pub(crate) since_ms: u64,
}

/// Parks a live run on a wait, replacing any earlier one (a run waits on one call at a time).
/// A finished run's wait is gone for good: parking it again fails.
pub(crate) fn park_wait(db: &Connection, run: &str, wait: &Wait) -> Result<()> {
    let changed = db
        .execute(
            &format!(
                "INSERT OR REPLACE INTO waits (run, idx, spec, effect, deadline_ms, since_ms)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6 WHERE {RUN_IS_LIVE}"
            ),
            params![
                run,
                i64::try_from(wait.idx)?,
                serde_json::to_string(&wait.spec)?,
                serde_json::to_string(&wait.effect)?,
                wait.deadline_ms.map(ms),
                ms(wait.since_ms),
            ],
        )
        .context("parking wait")?;
    if changed == 0 {
        bail!("run {run} is not live");
    }
    Ok(())
}

/// Drops a run's wait; true when there was one.
pub(crate) fn clear_wait(db: &Connection, run: &str) -> Result<bool> {
    Ok(db.execute("DELETE FROM waits WHERE run = ?1", [run])? > 0)
}

/// Runs whose wait's deadline is at or before `now_ms`.
pub(crate) fn due_waits(db: &Connection, now_ms: u64) -> Result<Vec<String>> {
    let mut statement = db.prepare(
        "SELECT run FROM waits WHERE deadline_ms IS NOT NULL AND deadline_ms <= ?1 ORDER BY deadline_ms",
    )?;
    let runs = statement
        .query_map([ms(now_ms)], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(runs)
}

pub(crate) fn load_wait(db: &Connection, run: &str) -> Result<Option<Wait>> {
    let row = db
        .query_row(
            "SELECT run, idx, spec, effect, deadline_ms, since_ms FROM waits WHERE run = ?1",
            [run],
            RawWait::read,
        )
        .optional()?;
    row.map(|raw| raw.decode().map(|(_, wait)| wait))
        .transpose()
}

/// Every parked wait by run, soonest deadline first (no deadline last).
pub(crate) fn list_waits(db: &Connection) -> Result<Vec<(String, Wait)>> {
    let mut statement = db.prepare(
        "SELECT run, idx, spec, effect, deadline_ms, since_ms FROM waits
         ORDER BY deadline_ms IS NULL, deadline_ms, since_ms, run",
    )?;
    let rows = statement
        .query_map([], RawWait::read)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter().map(RawWait::decode).collect()
}

struct RawWait {
    run: String,
    idx: i64,
    spec: String,
    effect: String,
    deadline_ms: Option<i64>,
    since_ms: i64,
}

impl RawWait {
    fn read(row: &Row) -> rusqlite::Result<Self> {
        Ok(Self {
            run: row.get(0)?,
            idx: row.get(1)?,
            spec: row.get(2)?,
            effect: row.get(3)?,
            deadline_ms: row.get(4)?,
            since_ms: row.get(5)?,
        })
    }

    fn decode(self) -> Result<(String, Wait)> {
        let run = self.run;
        let context = || format!("run {run}: malformed wait");
        let wait = Wait {
            idx: usize::try_from(self.idx).with_context(context)?,
            spec: serde_json::from_str(&self.spec).with_context(context)?,
            effect: serde_json::from_str(&self.effect).with_context(context)?,
            deadline_ms: self.deadline_ms.map(unms),
            since_ms: unms(self.since_ms),
        };
        Ok((run, wait))
    }
}

// ── Run log ────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LogLine {
    pub(crate) seq: u64,
    pub(crate) at_ms: u64,
    pub(crate) line: String,
}

/// Appends lines after a live run's last one, in one transaction.
pub(crate) fn append_log(
    db: &mut Connection,
    run: &str,
    lines: &[String],
    now_ms: u64,
) -> Result<()> {
    if lines.is_empty() {
        return Ok(());
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    require_live(&tx, run)?;
    let last: i64 = tx.query_row(
        "SELECT COALESCE(MAX(seq), -1) FROM run_log WHERE run = ?1",
        [run],
        |row| row.get(0),
    )?;
    {
        let mut insert =
            tx.prepare("INSERT INTO run_log (run, seq, at_ms, line) VALUES (?1, ?2, ?3, ?4)")?;
        let mut seq = last;
        for line in lines {
            seq = seq.saturating_add(1);
            insert.execute(params![run, seq, ms(now_ms), line])?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// Lines a run's log holds.
pub(crate) fn log_len(db: &Connection, run: &str) -> Result<usize> {
    let count: i64 = db.query_row(
        "SELECT COUNT(*) FROM run_log WHERE run = ?1",
        [run],
        |row| row.get(0),
    )?;
    Ok(usize::try_from(count).unwrap_or_default())
}

pub(crate) fn read_log(db: &Connection, run: &str) -> Result<Vec<LogLine>> {
    let mut statement =
        db.prepare("SELECT seq, at_ms, line FROM run_log WHERE run = ?1 ORDER BY seq")?;
    let lines = statement
        .query_map([run], |row| {
            Ok(LogLine {
                seq: unms(row.get(0)?),
                at_ms: unms(row.get(1)?),
                line: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(lines)
}

// ── Event read positions ───────────────────────────────────────────────

/// The last event sequence the engine handled from an outbox (0 before any).
#[cfg(test)]
pub(crate) fn read_position(db: &Connection, outbox: Outbox) -> Result<i64> {
    Ok(db
        .query_row(
            "SELECT seq FROM positions WHERE outbox = ?1",
            [outbox.as_str()],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or(0))
}

pub(crate) fn save_position(db: &mut Connection, outbox: Outbox, seq: i64) -> Result<()> {
    save_mark(db, outbox.as_str(), seq)
}

/// The saved position of an outbox, `None` before the engine first read it.
pub(crate) fn saved_position(db: &Connection, outbox: Outbox) -> Result<Option<i64>> {
    load_mark(db, outbox.as_str())
}

/// Schedule triggers keep when they last fired in `positions` too, under a `schedule:` key
/// (milliseconds), so a restart neither repeats nor forgets a firing.
pub(crate) fn schedule_mark(db: &Connection, key: &str) -> Result<Option<u64>> {
    Ok(load_mark(db, &schedule_key(key))?.map(unms))
}

pub(crate) fn save_schedule_mark(db: &mut Connection, key: &str, at_ms: u64) -> Result<()> {
    save_mark(db, &schedule_key(key), ms(at_ms))
}

/// Forgets a schedule that is no longer active.
pub(crate) fn drop_schedule_mark(db: &mut Connection, key: &str) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        "DELETE FROM positions WHERE outbox = ?1",
        [schedule_key(key)],
    )?;
    forget_passed(&tx)?;
    tx.commit()?;
    Ok(())
}

fn schedule_key(key: &str) -> String {
    format!("schedule:{key}")
}

/// Moves an outbox's position or a schedule's mark, and forgets the triggers it passed.
fn save_mark(db: &mut Connection, key: &str, at: i64) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        "INSERT INTO positions (outbox, seq) VALUES (?1, ?2)
         ON CONFLICT (outbox) DO UPDATE SET seq = excluded.seq",
        params![key, at],
    )?;
    forget_passed(&tx)?;
    tx.commit()?;
    Ok(())
}

fn load_mark(db: &Connection, key: &str) -> Result<Option<i64>> {
    Ok(db
        .query_row(
            "SELECT seq FROM positions WHERE outbox = ?1",
            [key],
            |row| row.get(0),
        )
        .optional()?)
}

// ── Triggers of removed runs ───────────────────────────────────────────
//
// `admit_run` finds a trigger read twice by the run it started. Removing that run would lose the
// record while the trigger can still come back: an outbox position held before the event by
// another flow's failing start, or a schedule mark whose save failed. `fired` keeps it until then.

/// What names a trigger in `fired`: its source and its place there. `None` for a start by hand,
/// which is never read again.
fn fired_place(trigger: &RunTrigger) -> Option<(&'static str, i64)> {
    match trigger {
        RunTrigger::Event { outbox, seq, .. } => Some((outbox.as_str(), *seq)),
        RunTrigger::Schedule { at_ms } => Some(("schedule", ms(*at_ms))),
        RunTrigger::Start { .. } => None,
    }
}

/// Whether `run`'s trigger already started a run of its flow that was removed since.
fn has_fired(tx: &Connection, run: &NewRun) -> Result<bool> {
    let Some((source, at)) = fired_place(&run.trigger) else {
        return Ok(false);
    };
    Ok(tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM fired
                        WHERE project = ?1 AND flow = ?2 AND source = ?3 AND at = ?4)",
        params![run.project, run.flow, source, at],
        |row| row.get(0),
    )?)
}

/// Keeps the trigger of `run`, about to be removed; [`forget_passed`] then drops it if nothing
/// can read it again. An unreadable trigger names nothing to keep.
fn keep_fired(tx: &Connection, run: &str) -> Result<()> {
    let (project, flow, trigger): (String, String, String) = tx.query_row(
        "SELECT project, flow, trigger FROM runs WHERE id = ?1",
        [run],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    if let Ok(trigger) = serde_json::from_str::<RunTrigger>(&trigger)
        && let Some((source, at)) = fired_place(&trigger)
    {
        tx.execute(
            "INSERT OR IGNORE INTO fired (project, flow, source, at) VALUES (?1, ?2, ?3, ?4)",
            params![project, flow, source, at],
        )?;
    }
    Ok(())
}

/// Drops the triggers nothing reads again: the outbox's position reached the event, or no mark
/// of the flow's schedules (`schedule:PROJECT/FLOW#...`, see `triggers`) is before the firing. A
/// run does not say which of its flow's schedules fired, so the earliest mark decides.
fn forget_passed(tx: &Connection) -> Result<()> {
    tx.execute(
        "DELETE FROM fired WHERE NOT EXISTS (
             SELECT 1 FROM positions WHERE seq < fired.at AND (
                 outbox = fired.source
                 OR (fired.source = 'schedule'
                     AND instr(outbox, 'schedule:' || project || '/' || flow || '#') = 1)))",
        [],
    )?;
    Ok(())
}

// ── Start counters ─────────────────────────────────────────────────────

/// What a counter counts (`counters.kind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Counter {
    Run,
    Worker,
}

impl Counter {
    fn as_str(self) -> &'static str {
        match self {
            Counter::Run => "run",
            Counter::Worker => "worker",
        }
    }
}

pub(crate) fn record_start(
    db: &Connection,
    project: &str,
    flow: &str,
    counter: Counter,
    at_ms: u64,
) -> Result<()> {
    db.execute(
        "INSERT INTO counters (project, flow, kind, at_ms) VALUES (?1, ?2, ?3, ?4)",
        params![project, flow, counter.as_str(), ms(at_ms)],
    )?;
    Ok(())
}

/// Starts at or after `since_ms`.
pub(crate) fn count_starts(
    db: &Connection,
    project: &str,
    flow: &str,
    counter: Counter,
    since_ms: u64,
) -> Result<u64> {
    let count: i64 = db.query_row(
        "SELECT COUNT(*) FROM counters WHERE project = ?1 AND flow = ?2 AND kind = ?3 AND at_ms >= ?4",
        params![project, flow, counter.as_str(), ms(since_ms)],
        |row| row.get(0),
    )?;
    Ok(unms(count))
}

/// Drops counters older than `before_ms`; returns how many.
pub(crate) fn prune_counters(db: &Connection, before_ms: u64) -> Result<usize> {
    Ok(db.execute("DELETE FROM counters WHERE at_ms < ?1", [ms(before_ms)])?)
}

// ── Helpers ────────────────────────────────────────────────────────────

/// Whether `error` is the constraint violation with this extended code.
fn is_constraint(error: &rusqlite::Error, extended: i32) -> bool {
    matches!(
        error,
        rusqlite::Error::SqliteFailure(failure, _)
            if failure.code == ErrorCode::ConstraintViolation
                && i32::from(failure.extended_code) == extended
    )
}

fn json_opt(text: Option<&str>) -> serde_json::Result<Option<Json>> {
    text.map(serde_json::from_str).transpose()
}

/// Milliseconds as SQLite stores them.
fn ms(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn unms(value: i64) -> u64 {
    u64::try_from(value).unwrap_or_default()
}

#[cfg(test)]
#[path = "runs_tests.rs"]
mod tests;
