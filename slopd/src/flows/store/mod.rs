//! `flows.sqlite3`: flow source versions, runs, journals, waits, run logs, decisions, event read
//! positions, triggers that fired for a removed run, start counters and pending run cleanups
//! (SW-690 contract; schema in `schema.sql`).
//!
//! This module owns opening, the typed column values shared by the engine (`flows::engine`)
//! and the Inbox (`flows::decisions`), and the `cleanups` rows. Each owner writes its own
//! tables through its own functions; nothing here holds policy.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use rusqlite::{Connection, TransactionBehavior};
use serde::{Deserialize, Serialize};

pub(crate) const FILE_NAME: &str = "flows.sqlite3";

/// Opens (creating 0600 in a 0700 directory) and prepares the schema. WAL when the filesystem
/// allows. `synchronous` is FULL, like `boards.sqlite3`, except inside [`without_sync`].
pub(crate) fn open(path: &Path) -> Result<Connection> {
    let parent = path
        .parent()
        .context("flows database needs a data directory")?;
    crate::paths::create_private_dir_all(parent)
        .with_context(|| format!("creating {}", parent.display()))?;
    crate::paths::create_private_file(path)
        .with_context(|| format!("creating {}", path.display()))?;
    let mut db = Connection::open(path).context("opening flows database")?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.pragma_update(None, "foreign_keys", true)?;
    if let Err(error) =
        db.pragma_update_and_check(None, "journal_mode", "wal", |r| r.get::<_, String>(0))
    {
        tracing::warn!("flows database journal mode: {error}");
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(include_str!("schema.sql"))?;
    upgrade(&tx)?;
    tx.commit()?;
    Ok(db)
}

/// Columns newer than their table, which `schema.sql` creates only when it is missing.
fn upgrade(db: &Connection) -> Result<()> {
    let pathless: bool = db.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM pragma_table_info('journal') WHERE name='path')",
        [],
        |row| row.get(0),
    )?;
    if pathless {
        db.execute("ALTER TABLE journal ADD COLUMN path TEXT", [])?;
    }
    Ok(())
}

/// Runs `write` without waiting for the disk: its commits are atomic and seen by every
/// connection at once, but a power loss may undo the last of them until a later commit syncs the
/// log. Only for changes that may come back undone. The settings a run's journal relies on
/// return however `write` ends. A database without a WAL keeps them throughout, since it needs
/// the syncs to stay whole.
pub(crate) fn without_sync<T>(
    db: &mut Connection,
    write: impl FnOnce(&mut Connection) -> Result<T>,
) -> Result<T> {
    struct Relaxed<'a> {
        db: &'a mut Connection,
        synchronous: i64,
        checkpoint: i64,
    }
    impl Drop for Relaxed<'_> {
        fn drop(&mut self) {
            for (pragma, value) in [
                ("synchronous", self.synchronous),
                ("wal_autocheckpoint", self.checkpoint),
            ] {
                if let Err(error) = self
                    .db
                    .pragma_update_and_check(None, pragma, value, |_| Ok(()))
                    && !matches!(error, rusqlite::Error::QueryReturnedNoRows)
                {
                    tracing::error!("restoring the flows database's {pragma}: {error}");
                }
            }
        }
    }

    let read =
        |db: &Connection, pragma: &str| db.pragma_query_value(None, pragma, |row| row.get(0));
    let mode: String = db.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
    if mode != "wal" {
        return write(db);
    }
    let relaxed = Relaxed {
        synchronous: read(db, "synchronous")?,
        checkpoint: read(db, "wal_autocheckpoint")?,
        db,
    };
    relaxed.db.pragma_update(None, "synchronous", "NORMAL")?;
    // A checkpoint syncs too: the next ordinary commit runs it.
    relaxed
        .db
        .pragma_update_and_check(None, "wal_autocheckpoint", 0, |_| Ok(()))?;
    write(relaxed.db)
}

macro_rules! text_enum {
    ($(#[$doc:meta])* $name:ident { $($(#[$vdoc:meta])* $variant:ident = $text:literal),* $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub(crate) enum $name {
            $($(#[$vdoc])* #[serde(rename = $text)] $variant,)*
        }

        impl $name {
            pub(crate) fn as_str(self) -> &'static str {
                match self { $($name::$variant => $text,)* }
            }

            pub(crate) fn parse(text: &str) -> Option<Self> {
                match text { $($text => Some($name::$variant),)* _ => None }
            }
        }
    };
}

text_enum! {
    /// A run's status. `waiting`: parked on a wait; `needs_you`: parked on a decision;
    /// `uncertain`: a call was started but not recorded as finished.
    RunStatus {
        Running = "running",
        Waiting = "waiting",
        NeedsYou = "needs_you",
        Uncertain = "uncertain",
        Done = "done",
        Failed = "failed",
        Cancelled = "cancelled",
    }
}

impl RunStatus {
    pub(crate) fn is_live(self) -> bool {
        !matches!(
            self,
            RunStatus::Done | RunStatus::Failed | RunStatus::Cancelled
        )
    }
}

text_enum! {
    /// A flow's mode (project config) and a run's mode (fixed at start).
    FlowMode {
        Off = "off",
        DryRun = "dry_run",
        On = "on",
    }
}

text_enum! {
    JournalState {
        Started = "started",
        Finished = "finished",
        /// The user skipped an uncertain call; replay raises "skipped" as the call's error.
        Skipped = "skipped",
    }
}

text_enum! {
    DecisionState {
        Open = "open",
        Answered = "answered",
        Withdrawn = "withdrawn",
        Expired = "expired",
    }
}

text_enum! {
    /// `none`, `optional`, `required`: whether an answer carries a comment, or a checked
    /// item its text.
    CommentRule {
        None = "none",
        Optional = "optional",
        Required = "required",
    }
}

/// How a run started (`runs.trigger`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum RunTrigger {
    /// UI, CLI or `flows.start` (then `parent` is set on the run).
    Start {
        by: crate::flows::events::Actor,
    },
    Event {
        outbox: crate::flows::events::Outbox,
        seq: i64,
        kind: String,
    },
    Schedule {
        at_ms: u64,
    },
}

/// A journaled call's outcome (`journal.outcome`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    Value(serde_json::Value),
    Error(String),
}

/// What a waiting run waits on (`waits.spec`). The engine re-checks the condition on every
/// matching event and on the maintenance tick; satisfied-at-once waits never park.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum WaitSpec {
    /// A task finished; with `gated`, done on a head that passed the gate.
    Task {
        task: String,
        gated: bool,
    },
    /// Any or all of several tasks and runs.
    Group {
        all: bool,
        tasks: Vec<String>,
        runs: Vec<String>,
    },
    Check {
        runs: Vec<String>,
    },
    Decision {
        decision: String,
    },
    CardColumn {
        cards: Vec<String>,
        column: String,
        /// The cards' keys, for showing what the run waits on (absent in older waits).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        keys: Vec<String>,
    },
    Event {
        trigger: crate::flows::api::decl::TriggerSpec,
        after_board: i64,
        after_workspace: i64,
    },
    Run {
        run: String,
    },
    Sleep,
}

/// One choice of a decision (`decisions.choices`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct DecisionChoice {
    pub(crate) key: String,
    pub(crate) label: String,
    pub(crate) comment: CommentRule,
}

/// One item of a decision (`decisions.items`): a row the user ticks or clears and may write
/// a line of text on. `checked` is the row's default; `input` whether it takes text, which a
/// `required` row needs only when ticked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct DecisionItem {
    pub(crate) key: String,
    pub(crate) label: String,
    #[serde(default)]
    pub(crate) description: String,
    pub(crate) checked: bool,
    pub(crate) input: CommentRule,
}

/// One item as answered (`decisions.answer_items`), in the asked order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DecisionItemAnswer {
    pub(crate) key: String,
    pub(crate) checked: bool,
    #[serde(default)]
    pub(crate) text: String,
}

impl DecisionItem {
    /// The row as a default answer gives it: its default tick and no text.
    pub(crate) fn default_answer(&self) -> DecisionItemAnswer {
        DecisionItemAnswer {
            key: self.key.clone(),
            checked: self.checked,
            text: String::new(),
        }
    }
}

// ── Pending cleanups ──
//
// A terminal run whose cleanup (open tasks, decisions) is still owed has a `cleanups` row,
// written in the transaction that ends the run. `attempts` doubles as the row's generation:
// a failed attempt bumps it, and a finished attempt deletes the row only at the generation it
// read, so a concurrent attempt that succeeded earlier never clears what a failed one owes.

/// Marks `run`'s cleanup pending, inside the caller's transaction (the one ending the run).
/// Idempotent: an existing mark stays as it is.
pub(crate) fn add_cleanup(db: &Connection, run: &str, now_ms: u64) -> Result<()> {
    db.execute(
        "INSERT OR IGNORE INTO cleanups (run_id, since_ms) VALUES (?1, ?2)",
        rusqlite::params![run, i64::try_from(now_ms).unwrap_or(i64::MAX)],
    )
    .context("marking a run's cleanup pending")?;
    Ok(())
}

/// The generation (`attempts`) of `run`'s pending cleanup; `None` when none is pending.
pub(crate) fn pending_cleanup(db: &Connection, run: &str) -> Result<Option<i64>> {
    use rusqlite::OptionalExtension;
    db.query_row(
        "SELECT attempts FROM cleanups WHERE run_id = ?1",
        [run],
        |row| row.get(0),
    )
    .optional()
    .context("reading a run's pending cleanup")
}

/// Marks `run`'s cleanup pending again and bumps its generation: an attempt failed, or a call
/// in flight at the end may have opened more.
pub(crate) fn retry_cleanup(db: &Connection, run: &str, now_ms: u64) -> Result<()> {
    db.execute(
        "INSERT INTO cleanups (run_id, since_ms) VALUES (?1, ?2)
         ON CONFLICT (run_id) DO UPDATE SET attempts = attempts + 1",
        rusqlite::params![run, i64::try_from(now_ms).unwrap_or(i64::MAX)],
    )
    .context("marking a run's cleanup for a retry")?;
    Ok(())
}

/// Deletes `run`'s pending cleanup if it is still at `generation`; false when it moved on (or
/// was already gone).
pub(crate) fn finish_cleanup(db: &Connection, run: &str, generation: i64) -> Result<bool> {
    Ok(db
        .execute(
            "DELETE FROM cleanups WHERE run_id = ?1 AND attempts = ?2",
            rusqlite::params![run, generation],
        )
        .context("clearing a run's pending cleanup")?
        > 0)
}

/// Runs whose cleanup is pending, oldest first: what recovery retries.
pub(crate) fn pending_cleanups(db: &Connection) -> Result<Vec<String>> {
    let mut statement = db.prepare("SELECT run_id FROM cleanups ORDER BY since_ms, run_id")?;
    let runs = statement
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()
        .context("listing pending run cleanups")?;
    Ok(runs)
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
