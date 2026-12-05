//! Read the ordered board tree inside the same transaction as its mutation.
use crate::shared::wire::{
    BoardAttachment, BoardCard, BoardCatalog, BoardCheckItem, BoardColumn, BoardComment, BoardLink,
    ProjectBoard,
};
use rusqlite::{Params, Result, Row, Transaction};

fn rows<T>(
    tx: &Transaction<'_>,
    sql: &str,
    args: impl Params,
    read: impl FnMut(&Row<'_>) -> Result<T>,
) -> Result<Vec<T>> {
    tx.prepare_cached(sql)?.query_map(args, read)?.collect()
}

pub(super) fn read(tx: &Transaction<'_>) -> Result<BoardCatalog> {
    read_filtered(tx, None)
}

pub(super) fn read_filtered(tx: &Transaction<'_>, task: Option<&str>) -> Result<BoardCatalog> {
    let mut boards = rows(
        tx,
        "SELECT id,name,archived,prefix FROM boards WHERE archived!=2 ORDER BY archived,id!='root',name,id",
        [],
        |r| {
            Ok(ProjectBoard {
                id: r.get(0)?,
                name: r.get(1)?,
                archived: r.get(2)?,
                prefix: r.get(3)?,
                ..Default::default()
            })
        },
    )?;
    for board in &mut boards {
        board.columns = rows(
            tx,
            "SELECT id,name FROM columns WHERE board=? ORDER BY position,id",
            [&board.id],
            |r| {
                Ok(BoardColumn {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    ..Default::default()
                })
            },
        )?;
        for column in &mut board.columns {
            column.cards = rows(
                tx,
                "SELECT id,title,description,assignee,public_key,priority FROM cards WHERE col=?1
                 AND (?2 IS NULL OR id IN (SELECT card FROM links WHERE kind='task' AND target=?2))
                 ORDER BY position,id",
                rusqlite::params![column.id, task],
                |r| {
                    Ok(BoardCard {
                        id: r.get(0)?,
                        title: r.get(1)?,
                        description: r.get(2)?,
                        assignee: r.get(3)?,
                        key: r.get(4)?,
                        priority: r.get(5)?,
                        ..Default::default()
                    })
                },
            )?;
            for card in &mut column.cards {
                card_details(tx, card)?;
            }
        }
    }
    if task.is_some() {
        for board in &mut boards {
            board.columns.retain(|column| !column.cards.is_empty());
        }
        boards.retain(|board| !board.columns.is_empty());
    }
    Ok(BoardCatalog {
        boards,
        ..Default::default()
    })
}

/// Keys, discussion, metadata and links that hang off one card.
fn card_details(tx: &Transaction<'_>, card: &mut BoardCard) -> Result<()> {
    card.previous_keys = rows(
        tx,
        "SELECT public_key FROM card_key_aliases WHERE card=? AND public_key!=? ORDER BY public_key",
        rusqlite::params![card.id, card.key],
        |r| r.get(0),
    )?;
    card.comments = rows(
        tx,
        "SELECT author,text,timestamp_ms,sequence FROM comments WHERE card=? ORDER BY sequence",
        [&card.id],
        discussion_entry,
    )?;
    card.activity = rows(
        tx,
        "SELECT author,text,timestamp_ms,sequence FROM card_activity WHERE card=? ORDER BY sequence",
        [&card.id],
        discussion_entry,
    )?;
    card.labels = rows(
        tx,
        "SELECT label FROM card_labels WHERE card=? ORDER BY label COLLATE NOCASE",
        [&card.id],
        |r| r.get(0),
    )?;
    card.checklist = rows(
        tx,
        "SELECT sequence,text,done FROM checklist_items WHERE card=? ORDER BY sequence",
        [&card.id],
        |r| {
            Ok(BoardCheckItem {
                id: r.get(0)?,
                text: r.get(1)?,
                done: r.get(2)?,
            })
        },
    )?;
    card.attachments = rows(
        tx,
        "SELECT id,name,mime,size,author,timestamp_ms FROM attachments WHERE card=? ORDER BY timestamp_ms,id",
        [&card.id],
        |r| {
            Ok(BoardAttachment {
                id: r.get(0)?,
                name: r.get(1)?,
                mime: r.get(2)?,
                size: r.get(3)?,
                author: r.get(4)?,
                timestamp_ms: r.get(5)?,
            })
        },
    )?;
    card.links = rows(
        tx,
        "SELECT kind,target FROM links WHERE card=? ORDER BY kind,target",
        [&card.id],
        |r| {
            Ok(BoardLink {
                kind: r.get(0)?,
                target: r.get(1)?,
            })
        },
    )?;
    Ok(())
}

fn discussion_entry(row: &Row<'_>) -> Result<BoardComment> {
    Ok(BoardComment {
        author: row.get(0)?,
        text: row.get(1)?,
        timestamp_ms: row.get(2)?,
        id: row.get(3)?,
    })
}

/// One attachment's owning board and bytes, unless its board is hidden or it is gone.
pub(super) fn attachment(
    tx: &Transaction<'_>,
    id: &str,
) -> Result<Option<(String, crate::shared::wire::BoardAttachmentData)>> {
    use rusqlite::OptionalExtension;
    tx.query_row(
        "SELECT columns.board,attachments.mime,attachments.data FROM attachments
         JOIN cards ON cards.id=attachments.card JOIN columns ON columns.id=cards.col
         JOIN boards ON boards.id=columns.board WHERE attachments.id=? AND boards.archived!=2",
        [id],
        |r| {
            Ok((
                r.get(0)?,
                crate::shared::wire::BoardAttachmentData {
                    mime: r.get(1)?,
                    data: r.get(2)?,
                },
            ))
        },
    )
    .optional()
}
