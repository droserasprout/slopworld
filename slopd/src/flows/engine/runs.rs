//! Typed access to the engine's tables in `flows.sqlite3`: sources, runs, journal, waits,
//! run log, event read positions and start counters. `flows::store` owns the schema and opening;
//! the Inbox (`flows::decisions`, M4) owns `decisions`.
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
use super::evaluate::{Sources, larger_than, sha256_hex, too_large_message};
use crate::flows::api::call::Call;
use crate::flows::events::{Actor, Outbox};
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
    pub(crate) owner: Actor,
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
    pub(crate) owner: Actor,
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
        "INSERT INTO runs (id, project, flow, entry, loads, inputs, trigger, key, subject, owner,
                           mode, status, parent, depth, started_ms, updated_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?15)",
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
            serde_json::to_string(&run.owner)?,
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
fn require_live(db: &Connection, run: &str) -> Result<()> {
    if !is_live(db, run)? {
        bail!("run {run} is not live");
    }
    Ok(())
}

const RUN_COLUMNS: &str = "id, project, flow, entry, loads, inputs, trigger, key, subject, owner, mode, \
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

/// Which in-flight spawns a run's end settles (their worker reservations, see below).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Settle {
    /// From outside the run's lane (a cancel): a spawn without a wait may still be executing,
    /// so it keeps its reservation until the lane records it or the cleanup settles it.
    Outside,
    /// From the run's lane: nothing of the run executes. `unexecuted` is a call journaled but
    /// never executed (a guard failed right before it).
    Lane { unexecuted: Option<usize> },
}

/// Ends a live run and drops its wait, in one transaction. Spawns that end with it are settled
/// in the same transaction (`settle`). A cancelled run's executor cleanup is marked pending
/// there too (`store::add_cleanup`), so a crash before the cleanup leaves it to recovery.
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
    settle_ended_spawns(&tx, run, settle, now_ms)?;
    tx.execute("DELETE FROM waits WHERE run = ?1", [run])?;
    if matches!(finish, Finish::Cancelled(_)) {
        crate::flows::store::add_cleanup(&tx, run, now_ms)?;
    }
    tx.commit()?;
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
    owner: String,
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
            owner: row.get(9)?,
            mode: row.get(10)?,
            status: row.get(11)?,
            agent_override: row.get(12)?,
            parent: row.get(13)?,
            depth: row.get(14)?,
            result: row.get(15)?,
            error: row.get(16)?,
            evaluations: row.get(17)?,
            started_ms: row.get(18)?,
            updated_ms: row.get(19)?,
            finished_ms: row.get(20)?,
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
            owner: serde_json::from_str(&self.owner).with_context(|| context("owner"))?,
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
    pub(crate) line: Option<u32>,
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

const JOURNAL_COLUMNS: &str = "idx, name, args, state, outcome, line, started_ms, finished_ms";

/// Journal columns as stored.
struct RawEntry {
    idx: i64,
    name: String,
    args: String,
    state: String,
    outcome: Option<String>,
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
            line: row.get(5)?,
            started_ms: row.get(6)?,
            finished_ms: row.get(7)?,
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
            line: self.line.and_then(|line| u32::try_from(line).ok()),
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
    line: Option<u32>,
    now_ms: u64,
) -> Result<()> {
    if larger_than(&call.args, MAX_VALUE_BYTES) {
        bail!(
            "run {run}: call {idx} ({}) has {}",
            call.name,
            too_large_message("arguments")
        );
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    insert_started(&tx, run, idx, call, line, now_ms)?;
    tx.commit()?;
    Ok(())
}

/// Inserts the `started` row inside the caller's transaction.
fn insert_started(
    tx: &Connection,
    run: &str,
    idx: usize,
    call: &Call,
    line: Option<u32>,
    now_ms: u64,
) -> Result<()> {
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
        "INSERT INTO journal (run, idx, name, args, state, line, started_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            run,
            i64::try_from(idx)?,
            call.name,
            serde_json::to_string(&call.args)?,
            JournalState::Started.as_str(),
            line,
            ms(now_ms),
        ],
    )?;
    Ok(())
}

// ── Worker reservations ──
//
// A `worker.spawn` call journaled `started` holds a reservation on its flow's worker limits
// until its outcome is recorded (or it parks on a wait, spawned), whatever happens to its run:
// the row is the reservation. An uncertain spawn keeps it, so its retry reuses it. A run's end
// settles the spawns it can (`settle_ended_spawns`); a spawn still executing at a cancel is
// settled by its lane when it returns ([`settle_spawn`]) or, after a crash, by the cancelled
// run's cleanup ([`settle_abandoned`]). Every spawn reserves in the transaction that
// journals it, after reading the reservations already held, so two runs of a flow cannot both
// pass a cap of one.

/// A flow's worker limits (`limits(workers_per_day=, live_workers=)`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct WorkerCaps {
    pub(crate) per_day: Option<u32>,
    pub(crate) live: Option<u32>,
}

/// What a spawn's reservation saw, read in the transaction that holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Reservation {
    /// The flow's other spawns holding a reservation, by (run, journal position): they count
    /// against both caps (against `live_workers` once each, see [`held_now`]).
    pub(crate) others: Vec<(String, usize)>,
    /// Why `workers_per_day` refuses this spawn.
    pub(crate) refusal: Option<String>,
}

/// One of [`Reservation::others`] as it stands later.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HeldNow {
    pub(crate) run: String,
    /// Still unsettled: its worker, if any, is not yet known by identity.
    pub(crate) unsettled: bool,
    /// The agents (stable identities) the run's settled or parked spawns produced.
    pub(crate) known: BTreeSet<String>,
}

/// The `effect` of an uncertain call's decision wait, which tells it from a call's own wait.
pub(crate) const UNCERTAIN_EFFECT: &str = "uncertain";

/// A spawn row holding a reservation: started, and not parked on its own (spawned) wait.
const HOLDS: &str = "j.name = 'worker.spawn' AND j.state = 'started'
     AND NOT EXISTS (SELECT 1 FROM waits w
                     WHERE w.run = j.run AND w.idx = j.idx AND w.effect != '\"uncertain\"')";

/// Journals a `worker.spawn` call as started and reserves it against `caps`, in one
/// transaction. A refused spawn is still journaled: the caller records the refusal as its
/// outcome, which releases the reservation.
pub(crate) fn record_spawn_started(
    db: &mut Connection,
    run: &str,
    idx: usize,
    call: &Call,
    line: Option<u32>,
    caps: WorkerCaps,
    now_ms: u64,
) -> Result<Reservation> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let reservation = reservation(&tx, run, idx, caps, now_ms)?;
    insert_started(&tx, run, idx, call, line, now_ms)?;
    tx.commit()?;
    Ok(reservation)
}

/// What the reservation the `worker.spawn` in flight at `idx` already holds sees now: a
/// retried spawn is checked again against the others.
pub(crate) fn recheck_spawn(
    db: &mut Connection,
    run: &str,
    idx: usize,
    caps: WorkerCaps,
    now_ms: u64,
) -> Result<Reservation> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Deferred)?;
    let reservation = reservation(&tx, run, idx, caps, now_ms)?;
    tx.commit()?;
    Ok(reservation)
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

fn reservation(
    tx: &Connection,
    run: &str,
    idx: usize,
    caps: WorkerCaps,
    now_ms: u64,
) -> Result<Reservation> {
    let (project, flow) = run_flow(tx, run)?;
    // Every run of the flow, ended ones too: a spawn outlives its run's cancel.
    let mut statement = tx.prepare(&format!(
        "SELECT j.run, j.idx FROM journal j JOIN runs r ON r.id = j.run
         WHERE r.project = ?1 AND r.flow = ?2 AND r.mode = 'on' AND {HOLDS}
           AND NOT (j.run = ?3 AND j.idx = ?4)
         ORDER BY j.run, j.idx"
    ))?;
    let others = statement
        .query_map(params![project, flow, run, i64::try_from(idx)?], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .map(|(run, idx)| Ok((run, usize::try_from(idx)?)))
        .collect::<Result<Vec<_>>>()?;
    let mut refusal = None;
    if let Some(cap) = caps.per_day {
        let since = now_ms.saturating_sub(24 * 3_600_000);
        let spawned = count_starts(tx, &project, &flow, Counter::Worker, since)?;
        let spawning = u64::try_from(others.len()).unwrap_or(u64::MAX);
        if spawned.saturating_add(spawning) >= u64::from(cap) {
            let spawning = if spawning > 0 {
                format!(" and is spawning {spawning}")
            } else {
                String::new()
            };
            refusal = Some(format!(
                "the flow spawned {spawned} workers in the last day{spawning}; limits(workers_per_day={cap})"
            ));
        }
    }
    Ok(Reservation { others, refusal })
}

/// The reservations a spawn saw, re-read after the host's live workers were: whether each is
/// still unsettled, and which agents its run's spawns are known to have produced, so a worker
/// visible both live and as a reservation is counted once.
pub(crate) fn held_now(db: &Connection, others: &[(String, usize)]) -> Result<Vec<HeldNow>> {
    let mut held = Vec::with_capacity(others.len());
    for (run, idx) in others {
        let unsettled: bool = db.query_row(
            &format!("SELECT EXISTS (SELECT 1 FROM journal j WHERE j.run = ?1 AND j.idx = ?2 AND {HOLDS})"),
            params![run, i64::try_from(*idx)?],
            |row| row.get(0),
        )?;
        let mut statement = db.prepare(
            "SELECT json_extract(outcome, '$.value.agent.id') FROM journal
              WHERE run = ?1 AND name = 'worker.spawn' AND state = 'finished'
             UNION SELECT json_extract(effect, '$.agent.id') FROM waits WHERE run = ?1",
        )?;
        let known = statement
            .query_map([run], |row| row.get::<_, Option<String>>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .collect();
        held.push(HeldNow {
            run: run.clone(),
            unsettled,
            known,
        });
    }
    Ok(held)
}

/// Settles the spawn at `idx` of a run that ended while it executed: its outcome is recorded
/// (the run's other writes are refused) and a spawned worker counts. Live runs record through
/// [`record_outcome`]; this changes nothing for them.
pub(crate) fn settle_spawn(
    db: &mut Connection,
    run: &str,
    idx: usize,
    outcome: &Outcome,
    spawned: bool,
    now_ms: u64,
) -> Result<bool> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let settled = settle_ended(
        &tx,
        run,
        &format!("idx = {}", i64::try_from(idx)?),
        outcome,
        spawned,
        now_ms,
    )?;
    tx.commit()?;
    Ok(settled > 0)
}

/// Settles the spawns of an ended run still journaled `started` with no wait: after a crash
/// nothing executes them, and whether they spawned is unknown, so each counts as a worker.
/// Runs only from the run's lane (its cleanup), after any call of it returned.
pub(crate) fn settle_abandoned(db: &mut Connection, run: &str, now_ms: u64) -> Result<usize> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let settled = settle_ended(
        &tx,
        run,
        "NOT EXISTS (SELECT 1 FROM waits w WHERE w.run = journal.run AND w.idx = journal.idx)",
        &Outcome::Error(ENDED_UNKNOWN.to_owned()),
        true,
        now_ms,
    )?;
    tx.commit()?;
    Ok(settled)
}

/// The outcome of a spawn whose run ended before it was known.
const ENDED_UNKNOWN: &str = "the run ended before this spawn's outcome was recorded";

/// Settles an ended run's started spawns matching `which` (SQL over `journal`) with `outcome`;
/// `spawned` counts a worker for each.
fn settle_ended(
    tx: &Connection,
    run: &str,
    which: &str,
    outcome: &Outcome,
    spawned: bool,
    now_ms: u64,
) -> Result<usize> {
    let settled = tx.execute(
        &format!(
            "UPDATE journal SET state = 'finished', outcome = ?2, finished_ms = ?3
             WHERE run = ?1 AND name = 'worker.spawn' AND state = 'started' AND ({which})
               AND NOT {RUN_IS_LIVE}"
        ),
        params![run, serde_json::to_string(outcome)?, ms(now_ms)],
    )?;
    if spawned {
        for _ in 0..settled {
            count_worker(tx, run, now_ms)?;
        }
    }
    Ok(settled)
}

/// At a run's end, in its transaction (after the status, before the waits go): a spawn parked
/// on its own wait has spawned and was counted then; an uncertain one may have, and counts now;
/// from the lane, one without a wait was cut off by a crash (counted) or never executed.
fn settle_ended_spawns(tx: &Connection, run: &str, settle: Settle, now_ms: u64) -> Result<()> {
    let parked = "EXISTS (SELECT 1 FROM waits w WHERE w.run = journal.run AND w.idx = journal.idx
                          AND w.effect != '\"uncertain\"')";
    let uncertain =
        "EXISTS (SELECT 1 FROM waits w WHERE w.run = journal.run AND w.idx = journal.idx
                             AND w.effect = '\"uncertain\"')";
    let ended =
        Outcome::Error("the run ended while the spawned worker's wait was pending".to_owned());
    settle_ended(tx, run, parked, &ended, false, now_ms)?;
    settle_ended(
        tx,
        run,
        uncertain,
        &Outcome::Error(ENDED_UNKNOWN.to_owned()),
        true,
        now_ms,
    )?;
    if let Settle::Lane { unexecuted } = settle {
        if let Some(idx) = unexecuted {
            let never = Outcome::Error("not executed: the run ended first".to_owned());
            settle_ended(
                tx,
                run,
                &format!("idx = {}", i64::try_from(idx)?),
                &never,
                false,
                now_ms,
            )?;
        }
        let waitless =
            "NOT EXISTS (SELECT 1 FROM waits w WHERE w.run = journal.run AND w.idx = journal.idx)";
        settle_ended(
            tx,
            run,
            waitless,
            &Outcome::Error(ENDED_UNKNOWN.to_owned()),
            true,
            now_ms,
        )?;
    }
    Ok(())
}

/// Takes back the call journaled `started` at `idx` that never executed (its guards could not
/// be read), so the next step dispatches it anew. Only the last entry, of a live run.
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
// without its status, an outcome without its wait cleared, or a spawn without its counter.

/// Records the outcome of the call in flight at `idx`; `spawned` counts a worker the call
/// spawned (`workers_per_day`), which also settles its reservation.
pub(crate) fn record_outcome(
    db: &mut Connection,
    run: &str,
    idx: usize,
    outcome: &Outcome,
    spawned: bool,
    now_ms: u64,
) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    record_finished(&tx, run, idx, outcome, now_ms)?;
    if spawned {
        count_worker(&tx, run, now_ms)?;
    }
    tx.commit()?;
    Ok(())
}

/// Parks the run on `wait` with `status` (`waiting`, `needs_you`); `spawned` counts the worker
/// a spawn that waits already started.
pub(crate) fn park(
    db: &mut Connection,
    run: &str,
    wait: &Wait,
    status: RunStatus,
    spawned: bool,
    now_ms: u64,
) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    park_wait(&tx, run, wait)?;
    set_status(&tx, run, status, now_ms)?;
    if spawned {
        count_worker(&tx, run, now_ms)?;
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
    record_finished(&tx, run, idx, outcome, now_ms)?;
    clear_wait(&tx, run)?;
    set_status(&tx, run, RunStatus::Running, now_ms)?;
    tx.commit()?;
    Ok(())
}

/// The uncertain call at `idx` skipped by the user, its decision wait dropped, the run running.
pub(crate) fn skip_call(db: &mut Connection, run: &str, idx: usize, now_ms: u64) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    record_skipped(&tx, run, idx, now_ms)?;
    clear_wait(&tx, run)?;
    set_status(&tx, run, RunStatus::Running, now_ms)?;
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

/// Counts a worker spawned by `run` against its flow.
fn count_worker(tx: &Connection, run: &str, now_ms: u64) -> Result<()> {
    let (project, flow) = run_flow(tx, run)?;
    record_start(tx, &project, &flow, Counter::Worker, now_ms)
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

pub(crate) fn save_position(db: &Connection, outbox: Outbox, seq: i64) -> Result<()> {
    db.execute(
        "INSERT INTO positions (outbox, seq) VALUES (?1, ?2)
         ON CONFLICT (outbox) DO UPDATE SET seq = excluded.seq",
        params![outbox.as_str(), seq],
    )?;
    Ok(())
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

pub(crate) fn save_schedule_mark(db: &Connection, key: &str, at_ms: u64) -> Result<()> {
    db.execute(
        "INSERT INTO positions (outbox, seq) VALUES (?1, ?2)
         ON CONFLICT (outbox) DO UPDATE SET seq = excluded.seq",
        params![schedule_key(key), ms(at_ms)],
    )?;
    Ok(())
}

fn schedule_key(key: &str) -> String {
    format!("schedule:{key}")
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
