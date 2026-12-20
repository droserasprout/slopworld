//! SQLite owns board membership, ordering and card metadata. Accepted project IDs
//! supply board liveness. No board operation controls a session or a worktree.
//! Card edits also write their flow events into the board outbox (`outbox`), in the
//! edit's own transaction; the flow engine reads them through [`BoardOutbox`].
mod action;
pub(crate) use action::Action;
mod edits;
pub(crate) use edits::{ATTACHMENT_LIMIT, Editor, ReviewHead, ReviewHeads, WorktreeTarget};
mod landing;
pub(crate) use landing::LandingCard;
mod decisions;
pub(crate) use decisions::DecisionActivity;
mod outbox;
pub(crate) use outbox::BoardOutbox;
mod once;
mod snapshot;
use crate::shared::wire;
use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
pub(crate) use snapshot::Filter;
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, OnceLock},
    time::Duration,
};
use tokio::sync::Notify;

/// A writer connection and a reader connection, each opened lazily so `prepare_cached`
/// statements carry across calls. Reads that change nothing use the reader, so in WAL
/// mode they read the last commit instead of queuing behind a write's sync.
#[derive(Clone)]
pub(crate) struct Store {
    path: PathBuf,
    db: Arc<Mutex<Option<Connection>>>,
    reader: Arc<Mutex<Option<Connection>>>,
    /// Set once the writer has prepared the schema: whether the file keeps a write-ahead
    /// log. Without one a reader would block on the writer's lock, so reads use the writer.
    wal: Arc<OnceLock<bool>>,
    /// Signalled after an edit commits that wrote flow events.
    appended: Arc<Notify>,
    /// Test hook: this many coming decision activity writes fail.
    #[cfg(test)]
    pub(crate) failing_decision_writes: Arc<std::sync::atomic::AtomicU32>,
}

impl Store {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            path,
            db: Arc::default(),
            reader: Arc::default(),
            wal: Arc::default(),
            appended: Arc::default(),
            #[cfg(test)]
            failing_decision_writes: Arc::default(),
        }
    }

    /// The store, signalling `appended` (shared with the workspace log) after each
    /// commit that wrote flow events.
    pub(crate) fn notifying(self, appended: Arc<Notify>) -> Self {
        Self { appended, ..self }
    }

    /// The board outbox, for the flow engine and retention.
    pub(crate) fn outbox(&self) -> BoardOutbox {
        BoardOutbox {
            store: self.clone(),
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
        self.run_edit(projects, edit.map(|(edit, editor)| (edit, editor, None)))
            .await
    }

    /// `run` for a flow run's edit, applied at most once per `token` (the run, the call's
    /// journal index and the edit's place in the call). A retry answers like the first
    /// attempt: `created` names the card an earlier add-card made.
    pub(crate) async fn run_once(
        &self,
        projects: Vec<(String, String)>,
        edit: wire::BoardEdit,
        editor: Editor,
        token: String,
    ) -> Result<wire::BoardCatalog> {
        self.run_edit(projects, Some((edit, editor, Some(token))))
            .await
    }

    async fn run_edit(
        &self,
        projects: Vec<(String, String)>,
        edit: Option<(wire::BoardEdit, Editor, Option<String>)>,
    ) -> Result<wire::BoardCatalog> {
        let live_project = edit
            .as_ref()
            .is_some_and(|(e, _, _)| projects.iter().any(|(id, _)| id == &e.board));
        let access = if edit.is_some() {
            Access::Write
        } else {
            Access::Read
        };
        let (catalog, wrote_events) = self
            .transaction(projects, access, move |tx, revision| {
                let Some((edit, editor, token)) = edit else {
                    let revision = revision.current(tx)?.revision(None);
                    return Ok((
                        wire::BoardCatalog {
                            revision,
                            ..snapshot::read(tx)?
                        },
                        false,
                    ));
                };
                let issued = outbox::last_seq(tx)?;
                let board = edit.board.clone();
                // Resolved before the edit: a removed card no longer resolves after it.
                let card = match Action::parse(&edit.action) {
                    Ok(action) if action.targets_card() => {
                        edits::find_card(tx, &board, &edit.card)?
                    }
                    _ => None,
                };
                let created = match token.as_deref() {
                    None => apply_board_edit(tx, edit, editor, live_project)?,
                    Some(token) => match once::applied(tx, token)? {
                        Some(created) => Some(created).filter(|id| !id.is_empty()),
                        None => {
                            let created = apply_board_edit(tx, edit, editor, live_project)?;
                            once::record(tx, token, created.as_deref())?;
                            created
                        }
                    },
                };
                let revision = revision.current(tx)?.revision(None);
                let touched: Option<Vec<String>> = created.clone().or(card).map(|card| vec![card]);
                let shown = match &touched {
                    Some(card) => Filter {
                        cards: Some(card),
                        ..Filter::default()
                    },
                    None => Filter {
                        board: Some(&board),
                        ..Filter::default()
                    },
                };
                let wrote_events = outbox::last_seq(tx)? != issued;
                Ok((
                    wire::BoardCatalog {
                        revision,
                        created: created.unwrap_or_default(),
                        ..snapshot::read_filtered(tx, shown)?
                    },
                    wrote_events,
                ))
            })
            .await?;
        if wrote_events {
            // One consumer (the engine): a stored permit covers a commit between its reads.
            self.appended.notify_one();
        }
        Ok(catalog)
    }

    /// A read as `request` asks. A `known` revision that is still current answers
    /// `unchanged` without reading the boards; an older one of the same store and scope
    /// answers a delta when the request asks for one.
    pub(crate) async fn read(
        &self,
        projects: Vec<(String, String)>,
        request: Read,
    ) -> Result<wire::BoardCatalog> {
        self.transaction(projects, Access::Read, move |tx, revision| {
            let scope = request.visible.as_deref().map(scope_tag);
            let stamp = revision.current(tx)?;
            let current = stamp.revision(scope.as_deref());
            if request.known.as_ref() == Some(&current) {
                return Ok(wire::BoardCatalog {
                    revision: current,
                    unchanged: true,
                    ..Default::default()
                });
            }
            let changed_since = request
                .known
                .as_deref()
                .filter(|_| request.delta && request.task.is_none() && request.cards.is_empty())
                .and_then(|known| stamp.since(known, scope.as_deref()));
            let picked = if request.cards.is_empty() {
                None
            } else {
                Some(snapshot::resolve(tx, &request.cards)?)
            };
            Ok(wire::BoardCatalog {
                revision: current,
                ..snapshot::read_filtered(
                    tx,
                    Filter {
                        task: request.task.as_deref(),
                        archived: request.archived,
                        cards: picked.as_deref(),
                        linked: true,
                        visible: request.visible.as_deref(),
                        changed_since,
                        summary: request.summary,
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

    /// Runs `operation` on the writer connection from a blocking caller (the outbox
    /// reader and retention), opening it, and so preparing the schema, if needed.
    fn blocking<T>(&self, operation: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let mut slot = connection(&self.db);
        let db = match slot.as_mut() {
            Some(db) => db,
            None => {
                let (db, wal) = open(&self.path)?;
                self.wal.get_or_init(|| wal);
                slot.insert(db)
            }
        };
        operation(db)
    }

    async fn transaction<T: Send + 'static>(
        &self,
        projects: Vec<(String, String)>,
        access: Access,
        operation: impl FnOnce(&Transaction<'_>, &Revision) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let store = self.clone();
        tokio::task::spawn_blocking(move || {
            let operation = match access {
                Access::Read if store.wal.get() == Some(&true) => {
                    match store.read_only(&projects, operation)? {
                        Ok(result) => return Ok(result),
                        Err(operation) => operation,
                    }
                }
                _ => operation,
            };
            let mut slot = connection(&store.db);
            let db = match slot.as_mut() {
                Some(db) => db,
                None => {
                    let (db, wal) = open(&store.path)?;
                    // A reopen after a dropped connection finds the same file mode.
                    store.wal.get_or_init(|| wal);
                    slot.insert(db)
                }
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

    /// Run a read on the reader connection, which never takes the writer's mutex or
    /// SQLite's write lock. A read that finds a board to archive hands its operation back
    /// for the writer, which reconciles under its lock.
    fn read_only<T, F>(&self, projects: &[(String, String)], operation: F) -> Result<Result<T, F>>
    where
        F: FnOnce(&Transaction<'_>, &Revision) -> Result<T>,
    {
        let mut slot = connection(&self.reader);
        let db = match slot.as_mut() {
            Some(db) => db,
            None => slot.insert(open_reader(&self.path)?),
        };
        let tx = db.transaction_with_behavior(TransactionBehavior::Deferred)?;
        if !stale_boards(&tx, projects)?.is_empty() {
            return Ok(Err(operation));
        }
        // The reader changes nothing, so the revision only reports the writer's last commit.
        let revision = Revision::since(&tx);
        let result = operation(&tx, &revision)?;
        tx.commit()?;
        Ok(Ok(result))
    }
}

/// A connection slot. A panic mid-transaction drops the connection; the next call reopens it.
fn connection(slot: &Mutex<Option<Connection>>) -> MutexGuard<'_, Option<Connection>> {
    slot.lock().unwrap_or_else(|poisoned| {
        let mut slot = poisoned.into_inner();
        *slot = None;
        slot
    })
}

/// What a read shows. Everything but `known` selects content; a reader that changes
/// any of it drops its revision.
#[derive(Clone, Debug, Default)]
pub(crate) struct Read {
    /// Only cards linked to this task.
    pub(crate) task: Option<String>,
    /// Archived cards too.
    pub(crate) archived: bool,
    /// The revision of the reader's held catalog, from a read with the same options.
    pub(crate) known: Option<String>,
    /// Answer an older `known` revision with only the cards changed since.
    pub(crate) delta: bool,
    /// Leave out comments and activity.
    pub(crate) summary: bool,
    /// Only the cards these IDs or keys name, and summaries of the cards they link to.
    pub(crate) cards: Vec<String>,
    /// Only these boards: the caller's permissions. Part of the revision, so a change
    /// of permissions is never answered `unchanged` or as a delta.
    pub(crate) visible: Option<Vec<String>>,
}

/// A stable tag for a set of visible boards. FNV-1a over the sorted IDs: the revision
/// persists across restarts, so the tag cannot depend on a per-process hasher.
fn scope_tag(visible: &[String]) -> String {
    let mut ids: Vec<&str> = visible.iter().map(String::as_str).collect();
    ids.sort_unstable();
    ids.dedup();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in ids.join("\n").bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// The persisted store revision. Any row change in a transaction bumps it once before
/// commit, so equal revisions mean equal snapshots, across restarts too. It counts this
/// connection's changes only: the daemon's writer connection is the board file's sole writer. The bump also
/// stamps the new counter on every card the transaction changed (`cards.changed`).
struct Revision {
    seen: Cell<u64>,
}

/// The store's identity and counter: a revision once rendered with a read's scope.
struct Stamp {
    store: String,
    counter: i64,
}

impl Stamp {
    fn revision(&self, scope: Option<&str>) -> String {
        match scope {
            Some(scope) => format!("{}-{}-{scope}", self.store, self.counter),
            None => format!("{}-{}", self.store, self.counter),
        }
    }

    /// The counter of an earlier revision of this store and scope, if a delta from it
    /// is sound: the same store, the same scope and not ahead of this one.
    fn since(&self, known: &str, scope: Option<&str>) -> Option<i64> {
        let mut parts = known.splitn(3, '-');
        let (store, counter) = (parts.next()?, parts.next()?.parse::<i64>().ok()?);
        (store == self.store && parts.next() == scope && counter <= self.counter).then_some(counter)
    }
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
            tx.execute(
                "UPDATE cards SET changed=(SELECT counter FROM board_revision) WHERE changed=-1",
                [],
            )?;
            self.seen.set(tx.total_changes());
        }
        Ok(())
    }

    /// The revision including this transaction's changes so far.
    fn current(&self, tx: &Transaction<'_>) -> Result<Stamp> {
        self.settle(tx)?;
        Ok(
            tx.query_row("SELECT store,counter FROM board_revision", [], |r| {
                Ok(Stamp {
                    store: r.get(0)?,
                    counter: r.get(1)?,
                })
            })?,
        )
    }
}

/// The writer connection, after it prepares the schema, and whether it keeps a write-ahead log.
fn open(path: &Path) -> Result<(Connection, bool)> {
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
    let wal =
        match db.pragma_update_and_check(None, "journal_mode", "wal", |r| r.get::<_, String>(0)) {
            Ok(mode) if mode == "wal" => true,
            Ok(mode) => {
                tracing::warn!("board database journal stays in {mode} mode");
                false
            }
            Err(error) => {
                tracing::warn!("board database journal mode: {error}");
                false
            }
        };
    prepare_schema(&mut db)?;
    Ok((db, wal))
}

/// The reader connection. The writer has already prepared the schema and the log; the
/// reader refuses writes, so `Revision` counts the writer's changes only.
fn open_reader(path: &Path) -> Result<Connection> {
    let db = Connection::open(path).context("opening board database for reads")?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.pragma_update(None, "query_only", true)?;
    Ok(db)
}

#[derive(Clone, Copy)]
enum Access {
    Read,
    Write,
}

/// `schema.sql` is idempotent, so it runs on every open. A store from before card
/// change stamps gains the column first, every card stamped with the current counter,
/// and a new store identity, so no reader takes a delta across the upgrade.
fn prepare_schema(db: &mut Connection) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let unstamped: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='cards')
         AND NOT EXISTS(SELECT 1 FROM pragma_table_info('cards') WHERE name='changed')",
        [],
        |r| r.get(0),
    )?;
    if unstamped {
        tx.execute(
            "ALTER TABLE cards ADD COLUMN changed INTEGER NOT NULL DEFAULT -1",
            [],
        )?;
    }
    let untimed: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='cards')
         AND NOT EXISTS(SELECT 1 FROM pragma_table_info('cards') WHERE name='created_ms')",
        [],
        |r| r.get(0),
    )?;
    if untimed {
        tx.execute_batch(
            "ALTER TABLE cards ADD COLUMN created_ms INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE cards ADD COLUMN updated_ms INTEGER NOT NULL DEFAULT 0;",
        )?;
    }
    create_tables(&tx)?;
    if untimed {
        backfill_card_times(&tx)?;
    }
    if unstamped {
        tx.execute_batch(
            "UPDATE board_revision SET store=lower(hex(randomblob(8)));
             UPDATE cards SET changed=(SELECT counter FROM board_revision);",
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// The board tables (`schema.sql`) and the flow event outbox; idempotent.
fn create_tables(db: &Connection) -> Result<()> {
    db.execute_batch(include_str!("schema.sql"))?;
    crate::application::flow_events::outbox::create(
        db,
        crate::application::flow_events::outbox::BOARD_TABLE,
    )
}

/// Cards from before `created_ms` and `updated_ms` take them from their recorded history:
/// the first and last timed activity entry, comment or picture. A card with none keeps
/// zero, which readers show as unknown rather than as an invented date. The update touches
/// neither `changed` nor a trigger's columns, so it is no content change.
fn backfill_card_times(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        "CREATE TEMP TABLE card_times AS
             SELECT card, MIN(timestamp_ms) AS first, MAX(timestamp_ms) AS last FROM (
                 SELECT card, timestamp_ms FROM card_activity WHERE timestamp_ms>0
                 UNION ALL SELECT card, timestamp_ms FROM comments WHERE timestamp_ms>0
                 UNION ALL SELECT card, timestamp_ms FROM attachments WHERE timestamp_ms>0
             ) GROUP BY card;
         UPDATE cards SET created_ms=card_times.first, updated_ms=card_times.last
             FROM card_times WHERE card_times.card=cards.id;
         DROP TABLE temp.card_times;",
    )?;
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

/// A new board's columns and their roles. Older boards keep what they have: nothing
/// guesses a role from a column's name.
const DEFAULT_COLUMNS: [(&str, &str); 6] = [
    ("Backlog", "backlog"),
    ("TODO", "ready"),
    ("In progress", "in_progress"),
    ("Review", "review"),
    ("Blocked", "blocked"),
    ("Done", "done"),
];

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
    for (position, (title, role)) in (0_i64..).zip(DEFAULT_COLUMNS) {
        let column = uuid::Uuid::new_v4().to_string();
        tx.execute(
            "INSERT INTO columns(id,board,position,name) VALUES(?,?,?,?)",
            params![column, id, position, title],
        )?;
        tx.execute(
            "INSERT INTO column_roles(col,board,role) VALUES(?,?,?)",
            params![column, id, role],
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
mod event_tests;
#[cfg(test)]
mod link_tests;
#[cfg(test)]
mod once_tests;
#[cfg(test)]
mod read_tests;
#[cfg(test)]
mod role_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod time_tests;
