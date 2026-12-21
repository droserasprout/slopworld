//! Typed access to the engine's tables in `flows.sqlite3`: sources, runs, journal, waits,
//! run log, event read positions and start counters. `flows::store` owns the schema and opening;
//! the Inbox (`flows::decisions`, M4) owns `decisions`.
//!
//! Plain functions over a [`Connection`]: no policy, no engine state. Multi-statement writes run
//! in one immediate transaction so a crash never leaves half a step. The engine loop (wave 2)
//! decides when to call them; these only keep the rows consistent (one call in flight per run,
//! no writes to finished runs).

use std::collections::BTreeMap;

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
/// the reply then names the run holding it.
pub(crate) fn create_run(db: &mut Connection, run: &NewRun) -> Result<Created> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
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
        Ok(_) => {
            tx.commit()?;
            Ok(Created::Run)
        }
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

/// Ends a live run and drops its wait, in one transaction.
pub(crate) fn finish_run(
    db: &mut Connection,
    run: &str,
    finish: &Finish,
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
    tx.execute("DELETE FROM waits WHERE run = ?1", [run])?;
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
    let mut statement = db.prepare(
        "SELECT idx, name, args, state, outcome, line, started_ms, finished_ms
         FROM journal WHERE run = ?1 ORDER BY idx",
    )?;
    let rows = statement
        .query_map([run], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<i64>>(5)?,
                row.get::<_, i64>(6)?,
                row.get::<_, Option<i64>>(7)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()
        .context("reading journal")?;
    let mut entries = Vec::with_capacity(rows.len());
    for (idx, name, args, state, outcome, line, started_ms, finished_ms) in rows {
        let context = || format!("run {run}: malformed journal entry {idx}");
        let idx = usize::try_from(idx).with_context(context)?;
        if idx != entries.len() {
            bail!("run {run}: journal has a gap before entry {idx}");
        }
        entries.push(JournalEntry {
            idx,
            call: Call {
                name,
                args: serde_json::from_str(&args).with_context(context)?,
            },
            state: JournalState::parse(&state).with_context(context)?,
            outcome: outcome
                .map(|outcome| serde_json::from_str(&outcome))
                .transpose()
                .with_context(context)?,
            line: line.and_then(|line| u32::try_from(line).ok()),
            started_ms: unms(started_ms),
            finished_ms: finished_ms.map(unms),
        });
    }
    Ok(entries)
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
    require_live(&tx, run)?;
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
