//! Validate destination identities under the SQLite write lock. Shifting a suffix
//! leaves gaps at the source but preserves its order on retries and moves between columns.
//! An archived card keeps its column and position but takes no edit until it is restored;
//! only restoring and deleting it act on it. Each card change is named as an
//! [`outbox::Change`] and written to the board outbox before the edit's transaction ends.
use super::action::Action;
use super::outbox::{self, Change, Changes};
use crate::flows::events::Actor;
use crate::shared::wire::BoardEdit;
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{OptionalExtension, Transaction, params};

fn required(value: &str, what: &str) -> Result<()> {
    ensure!(!value.trim().is_empty(), "{what} is required");
    Ok(())
}

/// A name shown on one line: a break or an escape in it would forge or garble that line in
/// lists that people and agents read.
fn single_line(value: &str, what: &str) -> Result<()> {
    required(value, what)?;
    ensure!(
        !value.chars().any(char::is_control),
        "{what} cannot contain line breaks or control characters"
    );
    Ok(())
}

/// What a card's title must be, once trimmed; a flow's dry run asks without an edit.
pub(crate) fn check_title(title: &str) -> Result<()> {
    single_line(title, "card title")
}

/// Who makes an edit, and the worktrees of the edited board's project that a worktree
/// link may name. Boards never read worktree records; the caller hands them in.
/// `author` is what card activity and comments show, `actor` what flow events record;
/// the caller resolves the actor's identity when it authenticates the edit.
#[derive(Clone, Debug)]
pub(crate) struct Editor {
    pub(crate) author: String,
    pub(crate) actor: Actor,
    pub(crate) worktrees: Vec<WorktreeTarget>,
}

impl Editor {
    pub(crate) fn new(actor: Actor, worktrees: Vec<WorktreeTarget>) -> Self {
        Self {
            author: actor.label(),
            actor,
            worktrees,
        }
    }
}

// Tests name an editor by its author alone.
#[cfg(test)]
impl From<&str> for Editor {
    fn from(author: &str) -> Self {
        Self::new(
            crate::application::flow_events::actor(author, None),
            Vec::new(),
        )
    }
}

#[cfg(test)]
impl From<String> for Editor {
    fn from(author: String) -> Self {
        Self::from(author.as_str())
    }
}

/// A worktree a link may name by ID, name or checkout path. Links store the ID.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct WorktreeTarget {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) path: String,
    pub(crate) head: ReviewHead,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum ReviewHead {
    #[default]
    Unavailable,
    Pending,
    Known(String),
}

/// The edit's transaction found worktree heads it must pin. The caller reads just
/// these outside the writer lock and retries the edit, which revalidates the links.
#[derive(Debug)]
pub(crate) struct ReviewHeads(pub(crate) Vec<String>);

impl std::fmt::Display for ReviewHeads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "review needs heads for {}", self.0.join(", "))
    }
}

impl std::error::Error for ReviewHeads {}

/// Apply one edit and write its card events; answers the ID of the card an add-card
/// created. Both happen in the caller's transaction, so a refused edit writes no event.
pub(super) fn apply(
    tx: &Transaction<'_>,
    e: &BoardEdit,
    editor: impl Into<Editor>,
) -> Result<Option<String>> {
    let editor = editor.into();
    let mut changes = Changes::default();
    let created = perform(tx, e, &editor, &mut changes)?;
    changes.record(tx, &e.board, &editor.actor)?;
    Ok(created)
}

fn perform(
    tx: &Transaction<'_>,
    e: &BoardEdit,
    editor: &Editor,
    changes: &mut Changes,
) -> Result<Option<String>> {
    let author = editor.author.as_str();
    let action = Action::parse(&e.action)?;
    ensure!(
        action == Action::AddCard || !has_details(e),
        "only add-card takes a description, labels, priority, assignee or links"
    );
    let archived: bool = tx
        .query_row(
            "SELECT archived FROM boards WHERE id=? AND archived!=2",
            [&e.board],
            |r| r.get(0),
        )
        .context("board no longer exists")?;
    if action == Action::DeleteArchive {
        ensure!(
            archived && e.confirm,
            "deleting an archived board requires explicit confirmation"
        );
        tx.execute("DELETE FROM boards WHERE id=?", [&e.board])?;
        return Ok(None);
    }
    ensure!(!archived, "board is archived");
    let mut resolved = e.clone();
    if action.targets_card() {
        resolved.card = resolve_card(tx, &e.board, &e.card)?;
        let archived = card_archived(tx, &resolved.card)?;
        match action {
            Action::RestoreCard => ensure!(archived, "card is not archived"),
            Action::RemoveCard => {}
            _ => ensure!(!archived, "card is archived; restore it first"),
        }
    }
    if !e.if_title.is_empty() {
        ensure!(
            matches!(action, Action::Title | Action::Describe),
            "only title and describe take an expected title"
        );
        expect_title(tx, &resolved.card, &e.if_title)?;
    }
    if matches!(action, Action::MoveCard | Action::AddCard) && !e.before.is_empty() {
        resolved.before = resolve_card(tx, &e.board, &e.before)?;
        ensure!(
            !card_archived(tx, &resolved.before)?,
            "destination card is archived"
        );
    }
    if matches!(
        action,
        Action::AddCard | Action::Title | Action::AddColumn | Action::RenameColumn
    ) {
        // A name built from command output often ends in a line break.
        resolved.text = resolved.text.trim().to_owned();
    }
    let e = &resolved;
    match action {
        Action::SetPrefix => {
            required(&e.text, "prefix")?;
            ensure!(
                e.text
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
                "invalid prefix"
            );
            super::reserve_prefix(tx, &e.board, &e.text)?;
            // The board-wide counter gives each card a unique numeric suffix across all its prefixes.
            tx.execute(
                "UPDATE cards SET public_key=?1 || '-' || substr(public_key,length(rtrim(public_key,'0123456789'))+1)
                 WHERE col IN (SELECT id FROM columns WHERE board=?2)", params![e.text,e.board])?;
            tx.execute(
                "UPDATE boards SET prefix=? WHERE id=?",
                params![e.text, e.board],
            )?;
        }
        Action::AddColumn => {
            single_line(&e.text, "column name")?;
            let position = column_position(tx, e)?;
            tx.execute(
                "INSERT INTO columns(id,board,position,name) VALUES(?,?,?,?)",
                params![uuid::Uuid::new_v4().to_string(), e.board, position, e.text],
            )?;
        }
        Action::AddCard => return add_card(tx, e, editor, changes).map(Some),
        Action::RenameColumn
        | Action::MoveColumn
        | Action::RemoveColumn
        | Action::ArchiveColumn
        | Action::SetColumnRole => edit_column(tx, action, e, author, changes)?,
        Action::MoveCard | Action::ArchiveCard | Action::RestoreCard => {
            place_card(tx, action, e, editor, changes)?;
        }
        Action::EnableBoard | Action::DisableBoard | Action::DeleteArchive => {
            bail!("unknown board action")
        }
        _ => {
            if let Some(change) = edit_card(tx, action, e, editor)? {
                changes.push(&e.card, change);
            }
        }
    }
    Ok(None)
}

/// Move, archive or restore a card: the edits that change where it is.
fn place_card(
    tx: &Transaction<'_>,
    action: Action,
    e: &BoardEdit,
    editor: &Editor,
    changes: &mut Changes,
) -> Result<()> {
    let author = editor.author.as_str();
    match action {
        Action::MoveCard => {
            let from: String =
                tx.query_row("SELECT col FROM cards WHERE id=?", [&e.card], |r| r.get(0))?;
            edit_column(tx, action, e, author, changes)?;
            // Entering review pins what was reviewed; a reorder inside it does not.
            if from != e.column {
                pin_reviewed(tx, &e.card, &editor.worktrees, None)?;
                changes.push(
                    &e.card,
                    Change::Moved {
                        from,
                        to: e.column.clone(),
                    },
                );
            }
        }
        Action::ArchiveCard => {
            for card in archive(tx, "cards.id=?1", &e.card, author)? {
                changes.push(&card, Change::Archived { restored: false });
            }
        }
        Action::RestoreCard => {
            let from: String =
                tx.query_row("SELECT col FROM cards WHERE id=?", [&e.card], |r| r.get(0))?;
            // As for a move: restored into the column it left, a card resumes its review.
            if restore(tx, e, author)? != from {
                pin_reviewed(tx, &e.card, &editor.worktrees, None)?;
            }
            changes.push(&e.card, Change::Archived { restored: true });
        }
        _ => bail!("unknown board action"),
    }
    Ok(())
}

/// Checked in the edit's transaction: a key that names another card than the writer
/// meant (guessed, or stale) fails instead of overwriting that card.
fn expect_title(tx: &Transaction<'_>, card: &str, expected: &str) -> Result<()> {
    let (key, title): (String, String) = tx.query_row(
        "SELECT public_key,title FROM cards WHERE id=?",
        [card],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    ensure!(
        title == expected,
        "card {key} is titled {title:?}, not {expected:?}; nothing was changed"
    );
    Ok(())
}

fn has_details(e: &BoardEdit) -> bool {
    !e.description.is_empty()
        || !e.labels.is_empty()
        || !e.priority.is_empty()
        || !e.assignee.is_empty()
        || !e.links.is_empty()
}

/// Create the card, then set each detail through the edit that would set it later, so
/// one call validates and records them the same way. Any refusal rolls the card back.
/// Its `card.created` event covers those first details.
fn add_card(
    tx: &Transaction<'_>,
    e: &BoardEdit,
    editor: &Editor,
    changes: &mut Changes,
) -> Result<String> {
    let author = editor.author.as_str();
    ensure_column(tx, e)?;
    check_title(&e.text)?;
    let position = card_position(tx, e)?;
    let id = uuid::Uuid::new_v4().to_string();
    let number: i64 = tx.query_row(
        "UPDATE board_counters SET issued=issued+1 WHERE owner=? RETURNING issued",
        [&e.board],
        |r| r.get(0),
    )?;
    tx.execute(
        "INSERT INTO cards(id,col,position,title,public_key,created_ms) SELECT ?,?,?,?,prefix || '-' || ?,CAST(unixepoch('subsec')*1000 AS INTEGER) FROM boards WHERE id=?",
        params![id, e.column, position, e.text, number, e.board],
    )?;
    column_activity(tx, &id, author, "Added to", &e.column)?;
    let detail = |action: Action, kind: &str, text: &str| -> Result<()> {
        let edit = BoardEdit {
            card: id.clone(),
            kind: kind.into(),
            text: text.into(),
            ..BoardEdit::default()
        };
        edit_card(tx, action, &edit, editor).map(drop)
    };
    if !e.description.is_empty() {
        detail(Action::Describe, "", &e.description)?;
    }
    if !e.assignee.trim().is_empty() {
        detail(Action::Assign, "", &e.assignee)?;
    }
    if !e.priority.is_empty() {
        detail(Action::Priority, "", &e.priority)?;
    }
    for name in &e.labels {
        detail(Action::Label, "", name)?;
    }
    for link in &e.links {
        detail(Action::Link, &link.kind, &link.target)?;
    }
    changes.push(
        &id,
        Change::Created {
            column: e.column.clone(),
        },
    );
    Ok(id)
}

fn resolve_card(tx: &Transaction<'_>, board: &str, reference: &str) -> Result<String> {
    find_card(tx, board, reference)?.context("card no longer belongs to this board")
}

/// The ID of the card a key, earlier key or ID names on a board, if any.
pub(super) fn find_card(
    tx: &Transaction<'_>,
    board: &str,
    reference: &str,
) -> rusqlite::Result<Option<String>> {
    tx.query_row("SELECT cards.id FROM cards JOIN columns ON cards.col=columns.id WHERE columns.board=?1 AND (cards.id=?2 OR cards.public_key=?2 OR cards.id=(SELECT card FROM card_key_aliases WHERE public_key=?2))", params![board,reference], |r| r.get(0)).optional()
}

fn card_archived(tx: &Transaction<'_>, card: &str) -> Result<bool> {
    Ok(
        tx.query_row("SELECT archived_ms!=0 FROM cards WHERE id=?", [card], |r| {
            r.get(0)
        })?,
    )
}

/// Archive the board's cards that `selection` picks (`?1` binds `value`), recording
/// the column each left. Archived cards are skipped, so a repeat changes nothing.
/// Answers the cards it archived.
fn archive(
    tx: &Transaction<'_>,
    selection: &str,
    value: &str,
    author: &str,
) -> Result<Vec<String>> {
    let picked = format!("SELECT id FROM cards WHERE archived_ms=0 AND {selection}");
    let cards: Vec<String> = tx
        .prepare(&format!("{picked} ORDER BY position,id"))?
        .query_map([value], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    tx.execute(
        &format!(
            "INSERT INTO card_activity(card,author,text,timestamp_ms)
             SELECT cards.id,?2,'Archived from ' || columns.name,CAST(unixepoch('subsec')*1000 AS INTEGER)
             FROM cards JOIN columns ON columns.id=cards.col WHERE cards.id IN ({picked})"
        ),
        params![value, author],
    )?;
    tx.execute(
        &format!(
            "UPDATE cards SET archived_ms=CAST(unixepoch('subsec')*1000 AS INTEGER)
             WHERE id IN ({picked})"
        ),
        [value],
    )?;
    Ok(cards)
}

/// Put an archived card back at the end of its column, or of the column the edit names.
/// Answers the column it is in now.
fn restore(tx: &Transaction<'_>, e: &BoardEdit, author: &str) -> Result<String> {
    let column = if e.column.is_empty() {
        tx.query_row("SELECT col FROM cards WHERE id=?", [&e.card], |r| {
            r.get::<_, String>(0)
        })?
    } else {
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM columns WHERE id=? AND board=?)",
            params![e.column, e.board],
            |r| r.get(0),
        )?;
        ensure!(exists, "destination column no longer belongs to this board");
        e.column.clone()
    };
    let position: i64 = tx.query_row(
        "SELECT COALESCE(MAX(position)+1,0) FROM cards WHERE col=?",
        [&column],
        |r| r.get(0),
    )?;
    tx.execute(
        "UPDATE cards SET archived_ms=0,col=?,position=? WHERE id=?",
        params![column, position, e.card],
    )?;
    column_activity(tx, &e.card, author, "Restored to", &column)?;
    Ok(column)
}

fn ensure_column(tx: &Transaction<'_>, e: &BoardEdit) -> Result<()> {
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM columns WHERE id=? AND board=?)",
        params![e.column, e.board],
        |r| r.get(0),
    )?;
    ensure!(exists, "destination column no longer belongs to this board");
    Ok(())
}

fn edit_column(
    tx: &Transaction<'_>,
    action: Action,
    e: &BoardEdit,
    author: &str,
    changes: &mut Changes,
) -> Result<()> {
    ensure_column(tx, e)?;
    match action {
        Action::RenameColumn => {
            single_line(&e.text, "column name")?;
            tx.execute(
                "UPDATE columns SET name=? WHERE id=?",
                params![e.text, e.column],
            )?;
        }
        Action::RemoveColumn => {
            let live: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM cards WHERE col=? AND archived_ms=0)",
                [&e.column],
                |r| r.get(0),
            )?;
            ensure!(!live, "move all cards out of the column first");
            // Archived cards outlive their column: they move to the board's first other
            // column, where a restore puts them back.
            let archived: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM cards WHERE col=?)",
                [&e.column],
                |r| r.get(0),
            )?;
            if archived {
                let moved = tx.execute(
                    "UPDATE cards SET col=(SELECT id FROM columns WHERE board=?1 AND id!=?2
                         ORDER BY position,id LIMIT 1)
                     WHERE col=?2 AND EXISTS(SELECT 1 FROM columns WHERE board=?1 AND id!=?2)",
                    params![e.board, e.column],
                )?;
                ensure!(
                    moved > 0,
                    "the last column still holds archived cards; delete them first"
                );
            }
            tx.execute("DELETE FROM columns WHERE id=?", [&e.column])?;
        }
        Action::ArchiveColumn => {
            for card in archive(tx, "col=?1", &e.column, author)? {
                changes.push(&card, Change::Archived { restored: false });
            }
        }
        Action::SetColumnRole => set_role(tx, e)?,
        Action::MoveColumn => {
            if e.before != e.column {
                let position = column_position(tx, e)?;
                tx.execute(
                    "UPDATE columns SET position=? WHERE id=?",
                    params![position, e.column],
                )?;
            }
        }
        Action::MoveCard => {
            let position = card_position(tx, e)?;
            // Capture both names before updating the card. A reorder or retried move
            // within the destination column has no status transition.
            tx.execute(
                "INSERT INTO card_activity(card,author,text,timestamp_ms)
                 SELECT cards.id,?2,'Moved: ' || src.name || ' → ' || dst.name,CAST(unixepoch('subsec')*1000 AS INTEGER)
                 FROM cards JOIN columns src ON src.id=cards.col JOIN columns dst ON dst.id=?3
                 WHERE cards.id=?1 AND src.id!=dst.id",
                params![e.card, author, e.column],
            )?;
            ensure!(
                tx.execute(
                    "UPDATE cards SET col=?,position=? WHERE id=?",
                    params![e.column, position, e.card]
                )? == 1,
                "card no longer exists"
            );
        }
        _ => bail!("unknown board action"),
    }
    Ok(())
}

/// The column roles, in board order. The only check on `column_roles.role`: the schema
/// has none, so a new role is a code change, not a migration.
const ROLES: [&str; 6] = [
    "backlog",
    "ready",
    "in_progress",
    "review",
    "blocked",
    "done",
];

/// Give a column a role, or clear it with empty text. A role another column holds is
/// refused, never moved silently: land and prime act on it.
fn set_role(tx: &Transaction<'_>, e: &BoardEdit) -> Result<()> {
    let role = e.text.trim();
    if role.is_empty() {
        tx.execute("DELETE FROM column_roles WHERE col=?", [&e.column])?;
        return Ok(());
    }
    ensure!(
        ROLES.contains(&role),
        "role must be one of {}, or empty to clear",
        ROLES.join(", ")
    );
    let holder: Option<String> = tx
        .query_row(
            "SELECT columns.name FROM column_roles JOIN columns ON columns.id=column_roles.col
             WHERE column_roles.board=? AND column_roles.role=? AND column_roles.col!=?",
            params![e.board, role, e.column],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(holder) = holder {
        bail!("{holder} already has role {role}; clear it first");
    }
    tx.execute(
        "INSERT INTO column_roles(col,board,role) VALUES(?1,?2,?3)
         ON CONFLICT(col) DO UPDATE SET role=excluded.role",
        params![e.column, e.board, role],
    )?;
    Ok(())
}

fn column_activity(
    tx: &Transaction<'_>,
    card: &str,
    author: &str,
    verb: &str,
    column: &str,
) -> Result<()> {
    tx.execute(
        "INSERT INTO card_activity(card,author,text,timestamp_ms) SELECT ?1,?2,?3 || ' ' || name,CAST(unixepoch('subsec')*1000 AS INTEGER) FROM columns WHERE id=?4",
        params![card, author, verb, column],
    )?;
    Ok(())
}

/// Answers the change the edit made, for the actions that produce card events.
fn edit_card(
    tx: &Transaction<'_>,
    action: Action,
    e: &BoardEdit,
    editor: &Editor,
) -> Result<Option<Change>> {
    let author = editor.author.as_str();
    // The label as stored: labels match without regard to case, and consumers match the
    // spelling `card.labeled` reported when it was added.
    let mut unlabeled = None;
    match action {
        Action::Title => {
            check_title(&e.text)?;
            // Unchanged saves (an editor blur) must not record activity.
            tx.execute(
                "UPDATE cards SET title=?1 WHERE id=?2 AND title IS NOT ?1",
                params![e.text, e.card],
            )?;
        }
        Action::Describe => {
            tx.execute(
                "UPDATE cards SET description=?1 WHERE id=?2 AND description IS NOT ?1",
                params![e.text, e.card],
            )?;
        }
        Action::Assign => {
            tx.execute(
                "UPDATE cards SET assignee=?1 WHERE id=?2 AND assignee IS NOT ?1",
                params![e.text.trim(), e.card],
            )?;
        }
        Action::EditComment => {
            required(&e.text, "comment")?;
            ensure!(
                tx.execute(
                    "UPDATE comments SET text=? WHERE card=? AND sequence=?",
                    params![e.text, e.card, e.entry_id],
                )? == 1,
                "comment no longer exists"
            );
        }
        Action::RemoveComment | Action::RemoveActivity => {
            let table = if action == Action::RemoveComment {
                "comments"
            } else {
                "card_activity"
            };
            ensure!(
                tx.execute(
                    &format!("DELETE FROM {table} WHERE card=? AND sequence=?"),
                    params![e.card, e.text.parse::<i64>()?]
                )? == 1,
                "entry no longer exists"
            );
        }
        Action::Comment => {
            required(&e.text, "comment")?;
            tx.execute(
                "INSERT INTO comments(card,author,text,timestamp_ms) VALUES(?,?,?,CAST(unixepoch('subsec')*1000 AS INTEGER))",
                params![e.card, author, e.text],
            )?;
        }
        Action::Link | Action::Unlink => return edit_link(tx, action, e, editor),
        Action::RemoveCard => {
            // Named while the card still resolves.
            let removed = outbox::removed(tx, &e.card)?;
            tx.execute("DELETE FROM cards WHERE id=?", [&e.card])?;
            return Ok(Some(removed));
        }
        Action::Unlabel => {
            unlabeled = tx
                .query_row(
                    "DELETE FROM card_labels WHERE card=? AND label=? RETURNING label",
                    params![e.card, e.text.trim()],
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            if unlabeled.is_none() {
                return Ok(None);
            }
        }
        Action::Priority
        | Action::Label
        | Action::AddCheck
        | Action::Check
        | Action::Uncheck
        | Action::EditCheck
        | Action::RemoveCheck => edit_metadata(tx, action, e)?,
        Action::Attach => attach(tx, e, author)?,
        Action::Detach => detach(tx, e)?,
        _ => bail!("unknown board action"),
    }
    // Read before the activity insert below resets it: whether the edit's own statement
    // changed a row. Triggers' writes do not count, and a repeated edit changes none.
    // A RETURNING statement's count is not reliable once its row was read, so an unlabel
    // decides from the row it returned.
    let changed = unlabeled.is_some() || tx.changes() > 0;
    let change = card_change(tx, action, e, unlabeled).filter(|_| changed);
    if changed && let Some(activity) = action.activity(&e.text) {
        tx.execute(
            "INSERT INTO card_activity(card,author,text,timestamp_ms) VALUES(?,?,?,CAST(unixepoch('subsec')*1000 AS INTEGER))",
            params![e.card, author, activity],
        )?;
    }
    Ok(change)
}

/// The event-worthy change a card edit's statement made, if it changed a row. Checklist
/// text, comment edits, activity removal and pictures produce no event. `unlabeled` is
/// the stored label an unlabel removed.
fn card_change(
    tx: &Transaction<'_>,
    action: Action,
    e: &BoardEdit,
    unlabeled: Option<String>,
) -> Option<Change> {
    Some(match action {
        Action::Title => Change::Updated { field: "title" },
        Action::Describe => Change::Updated {
            field: "description",
        },
        Action::Priority => Change::Updated { field: "priority" },
        Action::Assign => Change::Assigned {
            to: e.text.trim().to_owned(),
        },
        Action::Label => Change::Labeled {
            added: vec![e.text.trim().to_owned()],
            removed: Vec::new(),
        },
        Action::Unlabel => Change::Labeled {
            added: Vec::new(),
            removed: vec![unlabeled?],
        },
        // The comment's insert is the last statement, so its row ID is the new comment.
        Action::Comment => Change::Commented {
            comment: tx.last_insert_rowid(),
        },
        Action::Check | Action::Uncheck => Change::Checked {
            item: e.entry_id,
            done: action == Action::Check,
        },
        _ => return None,
    })
}

/// Attach or detach a link. Card and worktree targets resolve to one stored form, the
/// card or worktree ID, so every writer stores and matches the same text. An unlink
/// removes every form an older link may have stored; a link rewrites those to the ID.
fn edit_link(
    tx: &Transaction<'_>,
    action: Action,
    e: &BoardEdit,
    editor: &Editor,
) -> Result<Option<Change>> {
    required(&e.kind, "resource kind")?;
    required(&e.text, "resource target")?;
    let target = link_target(tx, e, &editor.worktrees, action == Action::Link)?;
    // Card keys match without regard to case; other targets match exactly.
    let delete = if e.kind == "card" {
        "DELETE FROM links WHERE card=? AND kind=? AND target=? COLLATE NOCASE"
    } else {
        "DELETE FROM links WHERE card=? AND kind=? AND target=?"
    };
    let mut removed = 0;
    for form in &target.forms {
        if action == Action::Unlink || *form != target.stored {
            removed += tx.execute(delete, params![e.card, e.kind, form])?;
        }
    }
    let changed = if action == Action::Unlink {
        ensure!(removed > 0, "not linked: {} {}", e.kind, e.text.trim());
        true
    } else {
        let added = tx.execute(
            "INSERT OR IGNORE INTO links(card,kind,target) VALUES(?,?,?)",
            params![e.card, e.kind, target.stored],
        )?;
        if e.kind == "worktree" {
            pin_reviewed(tx, &e.card, &editor.worktrees, Some(&target.stored))?;
        }
        // Rewriting an older form of the same link is no new attachment.
        added > 0 && removed == 0
    };
    if changed && let Some(activity) = action.activity(&e.text) {
        tx.execute(
            "INSERT INTO card_activity(card,author,text,timestamp_ms) VALUES(?,?,?,CAST(unixepoch('subsec')*1000 AS INTEGER))",
            params![e.card, editor.author, activity],
        )?;
    }
    Ok(changed.then(|| Change::Linked {
        kind: e.kind.clone(),
        target: target.stored,
        added: action == Action::Link,
    }))
}

/// While the card sits in the board's review-role column, record each linked worktree's
/// HEAD (or only `only`'s) as reviewed. Land refuses a branch that moved since. Worktrees
/// whose HEAD the editor did not read keep their earlier pin.
fn pin_reviewed(
    tx: &Transaction<'_>,
    card: &str,
    worktrees: &[WorktreeTarget],
    only: Option<&str>,
) -> Result<()> {
    let in_review: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM cards JOIN column_roles ON column_roles.col=cards.col
         WHERE cards.id=? AND column_roles.role='review')",
        [card],
        |r| r.get(0),
    )?;
    if !in_review {
        return Ok(());
    }
    let linked: Vec<String> = tx
        .prepare_cached("SELECT target FROM links WHERE card=? AND kind='worktree'")?
        .query_map([card], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let trees: Vec<&WorktreeTarget> = linked
        .iter()
        .filter(|target| only.is_none_or(|only| only == target.as_str()))
        .filter_map(|target| {
            worktrees
                .iter()
                .find(|tree| &tree.id == target && tree.id != "main")
        })
        .collect();
    let pending: Vec<String> = trees
        .iter()
        .filter(|tree| tree.head == ReviewHead::Pending)
        .map(|tree| tree.id.clone())
        .collect();
    if !pending.is_empty() {
        return Err(ReviewHeads(pending).into());
    }
    for tree in trees {
        let ReviewHead::Known(head) = &tree.head else {
            continue;
        };
        if head.is_empty() {
            continue;
        }
        tx.execute(
            "INSERT INTO reviewed_heads(card,worktree,head) VALUES(?1,?2,?3)
             ON CONFLICT(card,worktree) DO UPDATE SET head=excluded.head WHERE head!=excluded.head",
            params![card, tree.id, head],
        )?;
    }
    Ok(())
}

/// What a link stores, and every form of the same target a link may hold.
struct LinkTarget {
    stored: String,
    forms: Vec<String>,
}

impl LinkTarget {
    fn verbatim(text: &str) -> Self {
        Self {
            stored: text.into(),
            forms: vec![text.into()],
        }
    }
}

/// Resolve a link's target. A card resolves by ID, key or former key on any board; a
/// worktree by ID, name or checkout path among the editor's worktrees. A new link must
/// name a real target, and no card links to itself; an unlink of a target that no longer
/// resolves matches the stored text as given. Other kinds store their text.
fn link_target(
    tx: &Transaction<'_>,
    e: &BoardEdit,
    worktrees: &[WorktreeTarget],
    linking: bool,
) -> Result<LinkTarget> {
    let text = e.text.trim();
    match e.kind.as_str() {
        "card" => {
            let Some(card) = linked_card(tx, text)? else {
                ensure!(!linking, "no card {text}");
                return Ok(LinkTarget::verbatim(text));
            };
            ensure!(!linking || card != e.card, "a card cannot link to itself");
            let mut forms: Vec<String> = tx
                .prepare_cached(
                    "SELECT public_key FROM cards WHERE id=?1
                     UNION ALL SELECT public_key FROM card_key_aliases WHERE card=?1",
                )?
                .query_map([&card], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            forms.push(card.clone());
            Ok(LinkTarget {
                stored: card,
                forms,
            })
        }
        "worktree" => {
            let Some(tree) = linked_worktree(worktrees, text)? else {
                ensure!(!linking, "no worktree {text} in this project");
                return Ok(LinkTarget::verbatim(text));
            };
            Ok(LinkTarget {
                stored: tree.id.clone(),
                forms: vec![tree.id.clone(), tree.name.clone(), tree.path.clone()],
            })
        }
        _ => Ok(LinkTarget::verbatim(&e.text)),
    }
}

/// The card an ID, key or former key names on any board. Keys are unique across boards
/// and match without regard to case, as prefixes do.
fn linked_card(tx: &Transaction<'_>, reference: &str) -> Result<Option<String>> {
    Ok(tx
        .query_row(
            "SELECT id FROM cards WHERE id=?1 OR public_key=?1 COLLATE NOCASE
             UNION ALL SELECT card FROM card_key_aliases WHERE public_key=?1 COLLATE NOCASE
             LIMIT 1",
            [reference],
            |r| r.get(0),
        )
        .optional()?)
}

/// The worktree an ID, name or checkout path names. An ID wins; a name two worktrees
/// share is refused rather than guessed.
fn linked_worktree<'a>(
    worktrees: &'a [WorktreeTarget],
    reference: &str,
) -> Result<Option<&'a WorktreeTarget>> {
    if let Some(tree) = worktrees.iter().find(|tree| tree.id == reference) {
        return Ok(Some(tree));
    }
    let mut named = worktrees.iter().filter(|tree| tree.name == reference);
    if let (Some(tree), next) = (named.next(), named.next()) {
        ensure!(
            next.is_none(),
            "several worktrees are named {reference}; use an ID"
        );
        return Ok(Some(tree));
    }
    let path = reference.trim_end_matches('/');
    Ok(worktrees
        .iter()
        .find(|tree| !path.is_empty() && tree.path.trim_end_matches('/') == path))
}

/// Priority, labels and checklist items: card metadata that `edit_card` records as activity.
fn edit_metadata(tx: &Transaction<'_>, action: Action, e: &BoardEdit) -> Result<()> {
    match action {
        Action::Priority => {
            let priority = e.text.trim();
            ensure!(
                PRIORITIES.contains(&priority),
                "priority must be empty, low, medium, high or urgent"
            );
            tx.execute(
                "UPDATE cards SET priority=?1 WHERE id=?2 AND priority!=?1",
                params![priority, e.card],
            )?;
        }
        Action::Label => {
            tx.execute(
                "INSERT OR IGNORE INTO card_labels(card,label) VALUES(?,?)",
                params![e.card, label(&e.text)?],
            )?;
        }
        Action::AddCheck => {
            required(&e.text, "checklist item")?;
            tx.execute(
                "INSERT INTO checklist_items(card,text) VALUES(?,?)",
                params![e.card, e.text.trim()],
            )?;
        }
        Action::Check | Action::Uncheck => {
            let done = action == Action::Check;
            ensure!(check_item_exists(tx, e)?, "checklist item no longer exists");
            tx.execute(
                "UPDATE checklist_items SET done=?1 WHERE card=?2 AND sequence=?3 AND done!=?1",
                params![done, e.card, e.entry_id],
            )?;
        }
        Action::EditCheck => {
            required(&e.text, "checklist item")?;
            ensure!(
                tx.execute(
                    "UPDATE checklist_items SET text=? WHERE card=? AND sequence=?",
                    params![e.text.trim(), e.card, e.entry_id],
                )? == 1,
                "checklist item no longer exists"
            );
        }
        Action::RemoveCheck => {
            ensure!(
                tx.execute(
                    "DELETE FROM checklist_items WHERE card=? AND sequence=?",
                    params![e.card, e.entry_id],
                )? == 1,
                "checklist item no longer exists"
            );
        }
        _ => bail!("unknown board action"),
    }
    Ok(())
}

/// Largest accepted attachment. The board route raises its body limit to fit it.
pub(crate) const ATTACHMENT_LIMIT: usize = 10 * 1024 * 1024;
/// Image types browsers render inline; anything else could run as a document.
const ATTACHMENT_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

fn detach(tx: &Transaction<'_>, e: &BoardEdit) -> Result<()> {
    ensure!(
        tx.execute(
            "DELETE FROM attachments WHERE card=? AND id=?",
            params![e.card, e.text],
        )? == 1,
        "attachment no longer exists"
    );
    Ok(())
}

fn attach(tx: &Transaction<'_>, e: &BoardEdit, author: &str) -> Result<()> {
    ensure!(
        ATTACHMENT_TYPES.contains(&e.kind.as_str()),
        "attachments must be PNG, JPEG, GIF or WebP images"
    );
    ensure!(!e.data.is_empty(), "attachment is empty");
    ensure!(
        e.data.len() <= ATTACHMENT_LIMIT,
        "attachments are at most {} MiB",
        ATTACHMENT_LIMIT / (1024 * 1024)
    );
    let name = e.text.trim();
    let name = if name.is_empty() {
        "Pasted image"
    } else {
        name
    };
    tx.execute(
        "INSERT INTO attachments(id,card,name,mime,size,author,timestamp_ms,data)
         VALUES(?,?,?,?,?,?,CAST(unixepoch('subsec')*1000 AS INTEGER),?)",
        params![
            uuid::Uuid::new_v4().to_string(),
            e.card,
            name.chars().take(200).collect::<String>(),
            e.kind,
            i64::try_from(e.data.len())?,
            author,
            e.data
        ],
    )?;
    Ok(())
}

/// Priorities in ascending order; empty means none.
const PRIORITIES: [&str; 5] = ["", "low", "medium", "high", "urgent"];
const LABEL_LIMIT: usize = 40;

fn label(text: &str) -> Result<&str> {
    let label = text.trim();
    single_line(label, "label")?;
    ensure!(
        label.chars().count() <= LABEL_LIMIT,
        "labels are at most {LABEL_LIMIT} characters"
    );
    Ok(label)
}

fn check_item_exists(tx: &Transaction<'_>, e: &BoardEdit) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM checklist_items WHERE card=? AND sequence=?)",
        params![e.card, e.entry_id],
        |r| r.get(0),
    )?)
}

fn column_position(tx: &Transaction<'_>, e: &BoardEdit) -> Result<i64> {
    if e.before.is_empty() {
        return Ok(tx.query_row(
            "SELECT COALESCE(MAX(position)+1,0) FROM columns WHERE board=?",
            [&e.board],
            |r| r.get(0),
        )?);
    }
    let position = tx
        .query_row(
            "SELECT position FROM columns WHERE board=? AND id=?",
            params![e.board, e.before],
            |r| r.get(0),
        )
        .context("destination column moved or disappeared")?;
    tx.execute(
        "UPDATE columns SET position=position+1 WHERE board=? AND position>=?",
        params![e.board, position],
    )?;
    Ok(position)
}
fn card_position(tx: &Transaction<'_>, e: &BoardEdit) -> Result<i64> {
    if e.before.is_empty() {
        return Ok(tx.query_row(
            "SELECT COALESCE(MAX(position)+1,0) FROM cards WHERE col=?",
            [&e.column],
            |r| r.get(0),
        )?);
    }
    let position = tx
        .query_row(
            "SELECT position FROM cards WHERE col=? AND id=?",
            params![e.column, e.before],
            |r| r.get(0),
        )
        .context("destination card moved or disappeared")?;
    tx.execute(
        "UPDATE cards SET position=position+1 WHERE col=? AND position>=?",
        params![e.column, position],
    )?;
    Ok(position)
}
