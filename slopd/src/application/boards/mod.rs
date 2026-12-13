//! SQLite owns board membership, ordering and card metadata. Accepted project IDs
//! supply board liveness. No board operation controls a session or a worktree.
mod action;
pub(crate) use action::Action;
mod edits;
pub(crate) use edits::{ATTACHMENT_LIMIT, Editor, WorktreeTarget};
mod snapshot;
use crate::shared::wire;
use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
pub(crate) use snapshot::Filter;
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

/// One shared connection, opened lazily so `prepare_cached` statements carry across calls.
#[derive(Clone)]
pub(crate) struct Store {
    path: PathBuf,
    db: Arc<Mutex<Option<Connection>>>,
}

impl Store {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            path,
            db: Arc::default(),
        }
    }

    /// Apply an edit, or read every board without one. An edit's reply lists every
    /// visible board and column but only the cards it touched: the edited or created card,
    /// or the edited board's cards for a board edit. Readers that show more read again.
    /// The reply shows live cards only, so archiving a card or column leaves it out.
    pub(crate) async fn run(
        &self,
        projects: Vec<(String, String)>,
        edit: Option<(wire::BoardEdit, Editor)>,
    ) -> Result<wire::BoardCatalog> {
        let live_project = edit
            .as_ref()
            .is_some_and(|(e, _)| projects.iter().any(|(id, _)| id == &e.board));
        let access = if edit.is_some() {
            Access::Write
        } else {
            Access::Read
        };
        self.transaction(projects, access, move |tx, revision| {
            let Some((edit, editor)) = edit else {
                let revision = revision.current(tx)?;
                return Ok(wire::BoardCatalog {
                    revision,
                    ..snapshot::read(tx)?
                });
            };
            let board = edit.board.clone();
            // Resolved before the edit: a removed card no longer resolves after it.
            let card = match Action::parse(&edit.action) {
                Ok(action) if action.targets_card() => edits::find_card(tx, &board, &edit.card)?,
                _ => None,
            };
            let created = apply_board_edit(tx, edit, editor, live_project)?;
            let revision = revision.current(tx)?;
            let shown = match created.as_deref().or(card.as_deref()) {
                Some(card) => Filter {
                    card: Some(card),
                    ..Filter::default()
                },
                None => Filter {
                    board: Some(&board),
                    ..Filter::default()
                },
            };
            Ok(wire::BoardCatalog {
                revision,
                created: created.clone().unwrap_or_default(),
                ..snapshot::read_filtered(tx, shown)?
            })
        })
        .await
    }

    /// A read, optionally of one task's linked cards and with archived cards. A `known`
    /// revision that is still current answers `unchanged` without reading the boards.
    pub(crate) async fn read(
        &self,
        projects: Vec<(String, String)>,
        task: Option<String>,
        archived: bool,
        known: Option<String>,
    ) -> Result<wire::BoardCatalog> {
        self.transaction(projects, Access::Read, move |tx, revision| {
            let revision = revision.current(tx)?;
            if known.as_ref() == Some(&revision) {
                return Ok(wire::BoardCatalog {
                    revision,
                    unchanged: true,
                    ..Default::default()
                });
            }
            Ok(wire::BoardCatalog {
                revision,
                ..snapshot::read_filtered(
                    tx,
                    Filter {
                        task: task.as_deref(),
                        archived,
                        ..Filter::default()
                    },
                )?
            })
        })
        .await
    }

    /// An attachment with the board that owns it, for the caller's visibility check.
    pub(crate) async fn attachment(
        &self,
        projects: Vec<(String, String)>,
        id: String,
    ) -> Result<Option<(String, wire::BoardAttachmentData)>> {
        self.transaction(projects, Access::Read, move |tx, _| {
            Ok(snapshot::attachment(tx, &id)?)
        })
        .await
    }

    /// Lifecycle callers only need the identities still reserved by this store.
    pub(crate) async fn sync_projects(
        &self,
        projects: Vec<(String, String)>,
    ) -> Result<Vec<String>> {
        self.transaction(projects, Access::Read, |tx, _| {
            Ok(tx
                .prepare("SELECT lower(prefix) FROM board_prefixes UNION SELECT owner FROM board_counters")?
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?)
        })
        .await
    }

    async fn transaction<T: Send + 'static>(
        &self,
        projects: Vec<(String, String)>,
        access: Access,
        operation: impl FnOnce(&Transaction<'_>, &Revision) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let (path, db) = (self.path.clone(), Arc::clone(&self.db));
        tokio::task::spawn_blocking(move || {
            let mut slot = db.lock().unwrap_or_else(|poisoned| {
                let mut slot = poisoned.into_inner();
                *slot = None;
                slot
            });
            let db = match slot.as_mut() {
                Some(db) => db,
                None => slot.insert(open(&path)?),
            };
            // SQLite fails a SHARED to RESERVED upgrade beside a writer at once, so a read
            // that must archive restarts as IMMEDIATE, which waits in the busy handler.
            let mut tx = db.transaction_with_behavior(match access {
                Access::Read => TransactionBehavior::Deferred,
                Access::Write => TransactionBehavior::Immediate,
            })?;
            if matches!(access, Access::Read) && !stale_boards(&tx, &projects)?.is_empty() {
                drop(tx);
                tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            }
            let revision = Revision::since(&tx);
            reconcile(&tx, &projects)?;
            let result = operation(&tx, &revision)?;
            revision.settle(&tx)?;
            tx.commit()?;
            Ok(result)
        })
        .await?
    }
}

/// The persisted store revision. Any row change in a transaction bumps it once before
/// commit, so equal revisions mean equal snapshots, across restarts too. It counts this
/// connection's changes only: the daemon is the board file's sole writer.
struct Revision {
    seen: Cell<u64>,
}

impl Revision {
    fn since(tx: &Transaction<'_>) -> Self {
        Self {
            seen: Cell::new(tx.total_changes()),
        }
    }

    fn settle(&self, tx: &Transaction<'_>) -> Result<()> {
        if tx.total_changes() != self.seen.get() {
            tx.execute("UPDATE board_revision SET counter=counter+1", [])?;
            self.seen.set(tx.total_changes());
        }
        Ok(())
    }

    /// The revision including this transaction's changes so far.
    fn current(&self, tx: &Transaction<'_>) -> Result<String> {
        self.settle(tx)?;
        Ok(tx.query_row(
            "SELECT store || '-' || counter FROM board_revision",
            [],
            |r| r.get(0),
        )?)
    }
}

fn open(path: &Path) -> Result<Connection> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let parent = path
        .parent()
        .context("board database needs a data directory")?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)
        .with_context(|| format!("creating board directory {}", parent.display()))?;
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("creating board database {}", path.display()))?;
    let mut db = Connection::open(path).context("opening board database")?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.pragma_update(None, "foreign_keys", true)?;
    // One sync per commit instead of a rollback journal's several. Saves still survive power
    // loss: `synchronous` stays FULL. Some filesystems cannot hold a write-ahead log.
    match db.pragma_update_and_check(None, "journal_mode", "wal", |r| r.get::<_, String>(0)) {
        Ok(mode) if mode == "wal" => {}
        Ok(mode) => tracing::warn!("board database journal stays in {mode} mode"),
        Err(error) => tracing::warn!("board database journal mode: {error}"),
    }
    prepare_schema(&mut db)?;
    Ok(db)
}

#[derive(Clone, Copy)]
enum Access {
    Read,
    Write,
}

/// `schema.sql` is idempotent, so it runs on every open.
fn prepare_schema(db: &mut Connection) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(include_str!("schema.sql"))?;
    tx.commit()?;
    Ok(())
}

fn stale_boards(tx: &Transaction<'_>, projects: &[(String, String)]) -> Result<Vec<String>> {
    let mut active = tx.prepare("SELECT id FROM boards WHERE archived=0 OR (archived=2 AND EXISTS (SELECT 1 FROM columns JOIN cards ON cards.col=columns.id WHERE columns.board=boards.id))")?;
    let stale = active
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .filter(|id| !projects.iter().any(|(project, _)| project == id))
        .collect();
    Ok(stale)
}

fn reconcile(tx: &Transaction<'_>, projects: &[(String, String)]) -> Result<()> {
    for id in stale_boards(tx, projects)? {
        tx.execute("UPDATE boards SET archived=1 WHERE id=?", [id])?;
    }
    Ok(())
}

fn reserve_prefix(tx: &Transaction<'_>, owner: &str, prefix: &str) -> Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO board_prefixes(prefix,owner) VALUES(?,?)",
        params![prefix, owner],
    )?;
    let reserved: String = tx.query_row(
        "SELECT owner FROM board_prefixes WHERE prefix=?",
        [prefix],
        |r| r.get(0),
    )?;
    anyhow::ensure!(reserved == owner, "prefix already reserved");
    Ok(())
}

fn default_prefix(tx: &Transaction<'_>, name: &str) -> Result<String> {
    let parts: Vec<_> = name
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .filter(|part| !part.is_empty())
        .collect();
    let base = if parts.is_empty() {
        "project".into()
    } else {
        parts.join("-")
    };
    let mut prefix = base.clone();
    let mut suffix = 2;
    while tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM board_prefixes WHERE prefix=?)",
        [&prefix],
        |r| r.get::<_, bool>(0),
    )? {
        prefix = format!("{base}-{suffix}");
        suffix += 1;
    }
    Ok(prefix)
}

fn apply_board_edit(
    tx: &Transaction<'_>,
    edit: wire::BoardEdit,
    editor: Editor,
    live_project: bool,
) -> Result<Option<String>> {
    match Action::parse(&edit.action)? {
        Action::EnableBoard => {
            anyhow::ensure!(live_project, "project no longer exists");
            anyhow::ensure!(!edit.text.trim().is_empty(), "board name is required");
            ensure_board(tx, &edit.board, edit.text.trim(), &edit.prefix)?;
            if !edit.prefix.is_empty() {
                edits::apply(
                    tx,
                    &wire::BoardEdit {
                        action: "set-prefix".into(),
                        text: edit.prefix.clone(),
                        ..edit
                    },
                    editor,
                )?;
            }
        }
        Action::DisableBoard => {
            anyhow::ensure!(live_project, "project no longer exists");
            tx.execute("UPDATE boards SET archived=2 WHERE id=?", [&edit.board])?;
        }
        _ => return edits::apply(tx, &edit, editor),
    }
    Ok(None)
}

fn ensure_board(tx: &Transaction<'_>, id: &str, name: &str, requested_prefix: &str) -> Result<()> {
    let changed = tx
        .query_row(
            "SELECT name != ? OR archived != 0 FROM boards WHERE id=?",
            params![name, id],
            |r| r.get::<_, bool>(0),
        )
        .optional()?;
    if let Some(changed) = changed {
        if changed {
            tx.execute(
                "UPDATE boards SET name=?,archived=0 WHERE id=?",
                params![name, id],
            )?;
        }
        return Ok(());
    }
    let prefix = if requested_prefix.is_empty() {
        default_prefix(tx, name)?
    } else {
        requested_prefix.to_owned()
    };
    reserve_prefix(tx, id, &prefix)?;
    tx.execute(
        "INSERT OR IGNORE INTO board_counters(owner) VALUES(?)",
        [id],
    )?;
    tx.execute(
        "INSERT INTO boards(id,name,prefix) VALUES(?,?,?)",
        params![id, name, prefix],
    )?;
    // SQLite integers are i64; rusqlite does not bind usize.
    for (position, title) in (0_i64..).zip(["Backlog", "Ready", "In progress", "Done"]) {
        tx.execute(
            "INSERT INTO columns(id,board,position,name) VALUES(?,?,?,?)",
            params![uuid::Uuid::new_v4().to_string(), id, position, title],
        )?;
    }
    Ok(())
}

pub(crate) fn identities(cfg: &crate::config::Config) -> Vec<(String, String)> {
    cfg.projects
        .iter()
        .map(|p| (p.id.clone(), p.name.clone()))
        .collect()
}

#[cfg(test)]
mod archive_tests;
#[cfg(test)]
mod link_tests;
#[cfg(test)]
mod tests;
