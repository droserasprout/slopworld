//! Validate destination identities under the SQLite write lock. Shifting a suffix
//! leaves gaps at the source but preserves its order on retries and moves between columns.
//! An archived card keeps its column and position but takes no edit until it is restored;
//! only restoring and deleting it act on it.
use crate::shared::wire::BoardEdit;
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Transaction, params};

fn required(value: &str, what: &str) -> Result<()> {
    ensure!(!value.trim().is_empty(), "{what} is required");
    Ok(())
}

pub(super) fn apply(tx: &Transaction<'_>, e: &BoardEdit, author: &str) -> Result<()> {
    let archived: bool = tx
        .query_row(
            "SELECT archived FROM boards WHERE id=? AND archived!=2",
            [&e.board],
            |r| r.get(0),
        )
        .context("board no longer exists")?;
    if e.action == "delete-archive" {
        ensure!(
            archived && e.confirm,
            "deleting an archived board requires explicit confirmation"
        );
        tx.execute("DELETE FROM boards WHERE id=?", [&e.board])?;
        return Ok(());
    }
    ensure!(!archived, "board is archived");
    let mut resolved = e.clone();
    if !matches!(
        e.action.as_str(),
        "add-column"
            | "remove-column"
            | "rename-column"
            | "move-column"
            | "add-card"
            | "set-prefix"
            | "archive-column"
    ) {
        resolved.card = resolve_card(tx, &e.board, &e.card)?;
        let archived = card_archived(tx, &resolved.card)?;
        match e.action.as_str() {
            "restore-card" => ensure!(archived, "card is not archived"),
            "remove-card" => {}
            _ => ensure!(!archived, "card is archived; restore it first"),
        }
    }
    if matches!(e.action.as_str(), "move-card" | "add-card") && !e.before.is_empty() {
        resolved.before = resolve_card(tx, &e.board, &e.before)?;
        ensure!(
            !card_archived(tx, &resolved.before)?,
            "destination card is archived"
        );
    }
    let e = &resolved;
    match e.action.as_str() {
        "set-prefix" => {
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
        "add-column" => {
            required(&e.text, "column name")?;
            let position = column_position(tx, e)?;
            tx.execute(
                "INSERT INTO columns(id,board,position,name) VALUES(?,?,?,?)",
                params![uuid::Uuid::new_v4().to_string(), e.board, position, e.text],
            )?;
        }
        "rename-column" | "move-column" | "remove-column" | "add-card" | "move-card"
        | "archive-column" => {
            edit_column(tx, e, author)?;
        }
        "archive-card" => archive(tx, "cards.id=?1", &e.card, author)?,
        "restore-card" => restore(tx, e, author)?,
        _ => edit_card(tx, e, author)?,
    }
    Ok(())
}

fn resolve_card(tx: &Transaction<'_>, board: &str, reference: &str) -> Result<String> {
    tx.query_row("SELECT cards.id FROM cards JOIN columns ON cards.col=columns.id WHERE columns.board=?1 AND (cards.id=?2 OR cards.public_key=?2 OR cards.id=(SELECT card FROM card_key_aliases WHERE public_key=?2))", params![board,reference], |r| r.get(0)).context("card no longer belongs to this board")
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
fn archive(tx: &Transaction<'_>, selection: &str, value: &str, author: &str) -> Result<()> {
    let picked = format!("SELECT id FROM cards WHERE archived_ms=0 AND {selection}");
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
    Ok(())
}

/// Put an archived card back at the end of its column, or of the column the edit names.
fn restore(tx: &Transaction<'_>, e: &BoardEdit, author: &str) -> Result<()> {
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
    column_activity(tx, &e.card, author, "Restored to", &column)
}

fn edit_column(tx: &Transaction<'_>, e: &BoardEdit, author: &str) -> Result<()> {
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM columns WHERE id=? AND board=?)",
        params![e.column, e.board],
        |r| r.get(0),
    )?;
    ensure!(exists, "destination column no longer belongs to this board");
    match e.action.as_str() {
        "rename-column" => {
            required(&e.text, "column name")?;
            tx.execute(
                "UPDATE columns SET name=? WHERE id=?",
                params![e.text, e.column],
            )?;
        }
        "remove-column" => {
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
        "archive-column" => archive(tx, "col=?1", &e.column, author)?,
        "move-column" => {
            if e.before != e.column {
                let position = column_position(tx, e)?;
                tx.execute(
                    "UPDATE columns SET position=? WHERE id=?",
                    params![position, e.column],
                )?;
            }
        }
        "add-card" => {
            required(&e.text, "card title")?;
            let position = card_position(tx, e)?;
            let id = uuid::Uuid::new_v4().to_string();
            let number: i64 = tx.query_row(
                "UPDATE board_counters SET issued=issued+1 WHERE owner=? RETURNING issued",
                [&e.board],
                |r| r.get(0),
            )?;
            tx.execute(
                "INSERT INTO cards(id,col,position,title,public_key) SELECT ?,?,?,?,prefix || '-' || ? FROM boards WHERE id=?",
                params![id, e.column, position, e.text, number, e.board],
            )?;
            column_activity(tx, &id, author, "Added to", &e.column)?;
        }
        _ => {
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
    }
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

fn edit_card(tx: &Transaction<'_>, e: &BoardEdit, author: &str) -> Result<()> {
    match e.action.as_str() {
        "title" => {
            required(&e.text, "card title")?;
            // Unchanged saves (an editor blur) must not record activity.
            tx.execute(
                "UPDATE cards SET title=?1 WHERE id=?2 AND title IS NOT ?1",
                params![e.text, e.card],
            )?;
        }
        "describe" => {
            tx.execute(
                "UPDATE cards SET description=?1 WHERE id=?2 AND description IS NOT ?1",
                params![e.text, e.card],
            )?;
        }
        "assign" => {
            tx.execute(
                "UPDATE cards SET assignee=?1 WHERE id=?2 AND assignee IS NOT ?1",
                params![e.text.trim(), e.card],
            )?;
        }
        "edit-comment" => {
            required(&e.text, "comment")?;
            ensure!(
                tx.execute(
                    "UPDATE comments SET text=? WHERE card=? AND sequence=?",
                    params![e.text, e.card, e.entry_id],
                )? == 1,
                "comment no longer exists"
            );
        }
        "remove-comment" | "remove-activity" => {
            let table = if e.action == "remove-comment" {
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
        "comment" => {
            required(&e.text, "comment")?;
            tx.execute(
                "INSERT INTO comments(card,author,text,timestamp_ms) VALUES(?,?,?,CAST(unixepoch('subsec')*1000 AS INTEGER))",
                params![e.card, author, e.text],
            )?;
        }
        "link" => {
            required(&e.kind, "resource kind")?;
            required(&e.text, "resource target")?;
            tx.execute(
                "INSERT OR IGNORE INTO links(card,kind,target) VALUES(?,?,?)",
                params![e.card, e.kind, e.text],
            )?;
        }
        "unlink" => {
            tx.execute(
                "DELETE FROM links WHERE card=? AND kind=? AND target=?",
                params![e.card, e.kind, e.text],
            )?;
        }
        "remove-card" => {
            tx.execute("DELETE FROM cards WHERE id=?", [&e.card])?;
        }
        "priority" | "label" | "unlabel" | "add-check" | "check" | "uncheck" | "edit-check"
        | "remove-check" => edit_metadata(tx, e)?,
        "attach" => attach(tx, e, author)?,
        "detach" => detach(tx, e)?,
        _ => bail!("unknown board action"),
    }
    let activity = match e.action.as_str() {
        "title" => "Changed the title",
        "describe" => "Edited the description",
        "assign" => "Updated the assignment",
        "link" => "Attached a link",
        "unlink" => "Removed a link",
        "priority" if e.text.trim().is_empty() => "Cleared the priority",
        "priority" => "Changed the priority",
        "label" => "Added a label",
        "unlabel" => "Removed a label",
        "check" => "Completed a checklist item",
        "attach" => "Attached a picture",
        "detach" => "Removed a picture",
        _ => return Ok(()),
    };
    if tx.changes() > 0 {
        tx.execute(
            "INSERT INTO card_activity(card,author,text,timestamp_ms) VALUES(?,?,?,CAST(unixepoch('subsec')*1000 AS INTEGER))",
            params![e.card, author, activity],
        )?;
    }
    Ok(())
}

/// Priority, labels and checklist items: card metadata that `edit_card` records as activity.
fn edit_metadata(tx: &Transaction<'_>, e: &BoardEdit) -> Result<()> {
    match e.action.as_str() {
        "priority" => {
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
        "label" => {
            tx.execute(
                "INSERT OR IGNORE INTO card_labels(card,label) VALUES(?,?)",
                params![e.card, label(&e.text)?],
            )?;
        }
        "unlabel" => {
            tx.execute(
                "DELETE FROM card_labels WHERE card=? AND label=?",
                params![e.card, e.text.trim()],
            )?;
        }
        "add-check" => {
            required(&e.text, "checklist item")?;
            tx.execute(
                "INSERT INTO checklist_items(card,text) VALUES(?,?)",
                params![e.card, e.text.trim()],
            )?;
        }
        "check" | "uncheck" => {
            let done = e.action == "check";
            ensure!(check_item_exists(tx, e)?, "checklist item no longer exists");
            tx.execute(
                "UPDATE checklist_items SET done=?1 WHERE card=?2 AND sequence=?3 AND done!=?1",
                params![done, e.card, e.entry_id],
            )?;
        }
        "edit-check" => {
            required(&e.text, "checklist item")?;
            ensure!(
                tx.execute(
                    "UPDATE checklist_items SET text=? WHERE card=? AND sequence=?",
                    params![e.text.trim(), e.card, e.entry_id],
                )? == 1,
                "checklist item no longer exists"
            );
        }
        "remove-check" => {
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
    required(label, "label")?;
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
