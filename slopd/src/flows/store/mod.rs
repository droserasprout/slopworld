//! `flows.sqlite3`: flow source versions, runs, journals, waits, run logs, decisions, event read
//! positions and start counters (SW-690 contract; schema in `schema.sql`).
//!
//! This module owns opening and the typed column values shared by the engine (`flows::engine`)
//! and the Inbox (`flows::decisions`). Each owner writes its own tables through its own
//! functions; nothing here holds policy.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use rusqlite::{Connection, TransactionBehavior};
use serde::{Deserialize, Serialize};

pub(crate) const FILE_NAME: &str = "flows.sqlite3";

/// Opens (creating 0600 in a 0700 directory) and prepares the schema. WAL when the filesystem
/// allows; `synchronous` stays FULL, like `boards.sqlite3`.
pub(crate) fn open(path: &Path) -> Result<Connection> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let parent = path
        .parent()
        .context("flows database needs a data directory")?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)
        .with_context(|| format!("creating {}", parent.display()))?;
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(path)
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
    tx.commit()?;
    Ok(db)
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
    /// `none`, `optional`, `required`: whether an answer carries a comment.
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

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
