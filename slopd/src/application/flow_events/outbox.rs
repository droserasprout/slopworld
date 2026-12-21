//! SQL for one outbox table, shared by the board store (`flow_events` in `boards.sqlite3`,
//! written inside each edit's transaction) and the workspace log (`events` in
//! `events.sqlite3`). Callers own the connection, its transaction and its locking; this
//! module owns the row encoding (`events::OUTBOX_SCHEMA`) and the reads, prunes and caps.
use crate::flows::events::{Actor, Cause, EventKind, NewEvent, Outbox, WorkspaceEvent};
use anyhow::{Context, Result};
use rusqlite::{Connection, params};

/// The board outbox table, in `boards.sqlite3`.
pub(crate) const BOARD_TABLE: &str = "flow_events";
/// The workspace outbox table, in `events.sqlite3`.
pub(crate) const WORKSPACE_TABLE: &str = "events";

/// What retention keeps of an outbox whatever the engine has read, so an absent engine
/// cannot grow it without bound: the newest `KEEP_EVENTS` rows, none older than `KEEP_MS`.
pub(crate) const KEEP_EVENTS: i64 = 100_000;
pub(crate) const KEEP_MS: u64 = 30 * 24 * 60 * 60 * 1000;

/// Creates the table; idempotent, so it runs on every open.
pub(crate) fn create(db: &Connection, table: &str) -> Result<()> {
    db.execute_batch(&crate::flows::events::OUTBOX_SCHEMA.replace("{table}", table))
        .with_context(|| format!("creating outbox table {table}"))
}

/// Appends one event and answers its sequence. Inside the caller's transaction when it
/// holds one, so the event commits or rolls back with the change it describes.
pub(crate) fn insert(db: &Connection, table: &str, event: &NewEvent) -> Result<i64> {
    let actor = serde_json::to_string(&event.actor)?;
    let cause = event
        .cause
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let payload = serde_json::to_string(&event.kind)?;
    db.prepare_cached(&format!(
        "INSERT INTO {table}(kind,project,actor,cause,at_ms,payload) VALUES(?,?,?,?,?,?)"
    ))?
    .execute(params![
        event.kind.name(),
        event.project,
        actor,
        cause,
        i64::try_from(event.at_ms).unwrap_or(i64::MAX),
        payload
    ])?;
    Ok(db.last_insert_rowid())
}

/// Events with `seq > after`, oldest first, at most `limit`.
/// The last sequence `table` assigned (0 before the first event); events after it are new.
pub(crate) fn last_seq(db: &Connection, table: &str) -> Result<i64> {
    Ok(db
        .prepare_cached("SELECT COALESCE((SELECT seq FROM sqlite_sequence WHERE name=?),0)")?
        .query_row([table], |r| r.get(0))?)
}

pub(crate) fn read_after(
    db: &Connection,
    table: &str,
    outbox: Outbox,
    after: i64,
    limit: usize,
) -> Result<Vec<WorkspaceEvent>> {
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let mut statement = db.prepare_cached(&format!(
        "SELECT seq,project,actor,cause,at_ms,payload FROM {table} WHERE seq>? ORDER BY seq LIMIT ?"
    ))?;
    let rows = statement.query_map(params![after, limit], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, String>(5)?,
        ))
    })?;
    let mut events = Vec::new();
    for row in rows {
        let (seq, project, actor, cause, at_ms, payload) = row?;
        events.push(WorkspaceEvent {
            outbox,
            seq,
            project,
            actor: serde_json::from_str::<Actor>(&actor)
                .with_context(|| format!("{} event {seq}: actor", outbox.as_str()))?,
            cause: cause
                .as_deref()
                .map(serde_json::from_str::<Cause>)
                .transpose()
                .with_context(|| format!("{} event {seq}: cause", outbox.as_str()))?,
            at_ms: u64::try_from(at_ms).unwrap_or_default(),
            kind: serde_json::from_str::<EventKind>(&payload)
                .with_context(|| format!("{} event {seq}: payload", outbox.as_str()))?,
        });
    }
    Ok(events)
}

/// Drops events with `seq <= upto`. `AUTOINCREMENT` never reissues a pruned sequence,
/// so a saved read position stays valid after any prune.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "dry runs replay recorded events, so the engine leaves them to retention"
    )
)]
pub(crate) fn prune(db: &Connection, table: &str, upto: i64) -> Result<usize> {
    Ok(db
        .prepare_cached(&format!("DELETE FROM {table} WHERE seq<=?"))?
        .execute([upto])?)
}

/// Retention: drops events beyond the newest `keep` and those older than `before_ms`.
pub(crate) fn cap(db: &Connection, table: &str, keep: i64, before_ms: u64) -> Result<usize> {
    let before_ms = i64::try_from(before_ms).unwrap_or(i64::MAX);
    Ok(db
        .prepare_cached(&format!(
            "DELETE FROM {table} WHERE at_ms<?1
             OR seq<=(SELECT seq FROM {table} ORDER BY seq DESC LIMIT 1 OFFSET ?2)"
        ))?
        .execute(params![before_ms, keep])?)
}

/// The cutoff time retention applies now.
pub(crate) fn retention_cutoff() -> u64 {
    crate::clock::unix_ms().saturating_sub(KEEP_MS)
}
