//! Write tokens for flow runs' board edits (SW-693): an edit carrying a token applies once.
//! A retried call (the engine retries repeatable calls after a crash) finds its token and
//! answers what the first attempt created instead of applying again. The token row is
//! written in the edit's own transaction, so a refused edit records no token.
use anyhow::Result;
use rusqlite::{OptionalExtension, Transaction, params};

/// How long a token is kept; far beyond any retry of the call that wrote it.
const RETAIN_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// What an earlier edit with `token` created (`Some("")` for an edit that created no
/// card), or None when no edit carried it.
pub(super) fn applied(tx: &Transaction<'_>, token: &str) -> Result<Option<String>> {
    Ok(tx
        .prepare_cached("SELECT created FROM flow_writes WHERE token=?")?
        .query_row([token], |row| row.get(0))
        .optional()?)
}

/// Records `token` as applied, dropping tokens past retention.
pub(super) fn record(tx: &Transaction<'_>, token: &str, created: Option<&str>) -> Result<()> {
    tx.execute(
        "DELETE FROM flow_writes WHERE at_ms < CAST(unixepoch('subsec')*1000 AS INTEGER) - ?",
        [RETAIN_MS],
    )?;
    tx.execute(
        "INSERT INTO flow_writes(token,created,at_ms) VALUES(?,?,CAST(unixepoch('subsec')*1000 AS INTEGER))",
        params![token, created.unwrap_or_default()],
    )?;
    Ok(())
}
