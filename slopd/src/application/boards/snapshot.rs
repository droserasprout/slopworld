//! Read the ordered board tree inside the same transaction as its mutation. A read costs
//! a fixed number of queries: each level and each card detail table is read once and
//! grouped by its owner.
use crate::shared::wire::{
    BoardAttachment, BoardCard, BoardCatalog, BoardCheckItem, BoardColumn, BoardComment, BoardLink,
    ProjectBoard,
};
use rusqlite::{Params, Result, Row, Transaction, params};
use std::collections::HashMap;

#[cfg(test)]
thread_local! {
    /// Snapshot queries issued on this thread, so tests can bound a read's cost.
    pub(super) static QUERIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn rows<T>(
    tx: &Transaction<'_>,
    sql: &str,
    args: impl Params,
    read: impl FnMut(&Row<'_>) -> Result<T>,
) -> Result<Vec<T>> {
    #[cfg(test)]
    QUERIES.with(|count| count.set(count.get() + 1));
    tx.prepare_cached(sql)?.query_map(args, read)?.collect()
}

/// Rows keyed by their first column, in query order within each key.
fn grouped<T>(
    tx: &Transaction<'_>,
    sql: &str,
    args: impl Params,
    mut read: impl FnMut(&Row<'_>) -> Result<T>,
) -> Result<HashMap<String, Vec<T>>> {
    let mut groups: HashMap<String, Vec<T>> = HashMap::new();
    for (owner, item) in rows(tx, sql, args, |r| Ok((r.get(0)?, read(r)?)))? {
        groups.entry(owner).or_default().push(item);
    }
    Ok(groups)
}

/// Card detail queries select from the cards a read shows; `?1` is the optional task filter.
macro_rules! shown_cards {
    ($query:literal) => {
        concat!(
            "WITH shown AS (SELECT cards.id FROM cards JOIN columns ON columns.id=cards.col
             JOIN boards ON boards.id=columns.board WHERE boards.archived!=2
             AND (?1 IS NULL OR cards.id IN (SELECT card FROM links WHERE kind='task' AND target=?1))) ",
            $query
        )
    };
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
    let mut columns = grouped(
        tx,
        "SELECT columns.board,columns.id,columns.name FROM columns
         JOIN boards ON boards.id=columns.board WHERE boards.archived!=2
         ORDER BY columns.position,columns.id",
        [],
        |r| {
            Ok(BoardColumn {
                id: r.get(1)?,
                name: r.get(2)?,
                ..Default::default()
            })
        },
    )?;
    let mut cards = grouped(
        tx,
        shown_cards!(
            "SELECT col,id,title,description,assignee,public_key,priority FROM cards
             WHERE id IN shown ORDER BY position,id"
        ),
        params![task],
        |r| {
            Ok(BoardCard {
                id: r.get(1)?,
                title: r.get(2)?,
                description: r.get(3)?,
                assignee: r.get(4)?,
                key: r.get(5)?,
                priority: r.get(6)?,
                ..Default::default()
            })
        },
    )?;
    let mut details = CardDetails::read(tx, task)?;
    for board in &mut boards {
        board.columns = columns.remove(&board.id).unwrap_or_default();
        for column in &mut board.columns {
            column.cards = cards.remove(&column.id).unwrap_or_default();
            for card in &mut column.cards {
                details.fill(card);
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

/// Keys, discussion, metadata and links of every shown card, keyed by card ID.
struct CardDetails {
    previous_keys: HashMap<String, Vec<String>>,
    comments: HashMap<String, Vec<BoardComment>>,
    activity: HashMap<String, Vec<BoardComment>>,
    labels: HashMap<String, Vec<String>>,
    checklist: HashMap<String, Vec<BoardCheckItem>>,
    attachments: HashMap<String, Vec<BoardAttachment>>,
    links: HashMap<String, Vec<BoardLink>>,
}

impl CardDetails {
    fn read(tx: &Transaction<'_>, task: Option<&str>) -> Result<Self> {
        Ok(Self {
            previous_keys: grouped(
                tx,
                shown_cards!(
                    "SELECT aliases.card,aliases.public_key FROM card_key_aliases aliases
                     JOIN cards ON cards.id=aliases.card
                     WHERE aliases.card IN shown AND aliases.public_key!=cards.public_key
                     ORDER BY aliases.public_key"
                ),
                params![task],
                |r| r.get(1),
            )?,
            comments: grouped(
                tx,
                shown_cards!(
                    "SELECT card,author,text,timestamp_ms,sequence FROM comments
                     WHERE card IN shown ORDER BY sequence"
                ),
                params![task],
                discussion_entry,
            )?,
            activity: grouped(
                tx,
                shown_cards!(
                    "SELECT card,author,text,timestamp_ms,sequence FROM card_activity
                     WHERE card IN shown ORDER BY sequence"
                ),
                params![task],
                discussion_entry,
            )?,
            labels: grouped(
                tx,
                shown_cards!(
                    "SELECT card,label FROM card_labels WHERE card IN shown
                     ORDER BY label COLLATE NOCASE"
                ),
                params![task],
                |r| r.get(1),
            )?,
            checklist: grouped(
                tx,
                shown_cards!(
                    "SELECT card,sequence,text,done FROM checklist_items WHERE card IN shown
                     ORDER BY sequence"
                ),
                params![task],
                |r| {
                    Ok(BoardCheckItem {
                        id: r.get(1)?,
                        text: r.get(2)?,
                        done: r.get(3)?,
                    })
                },
            )?,
            attachments: grouped(
                tx,
                shown_cards!(
                    "SELECT card,id,name,mime,size,author,timestamp_ms FROM attachments
                     WHERE card IN shown ORDER BY timestamp_ms,id"
                ),
                params![task],
                |r| {
                    Ok(BoardAttachment {
                        id: r.get(1)?,
                        name: r.get(2)?,
                        mime: r.get(3)?,
                        size: r.get(4)?,
                        author: r.get(5)?,
                        timestamp_ms: r.get(6)?,
                    })
                },
            )?,
            links: grouped(
                tx,
                shown_cards!(
                    "SELECT card,kind,target FROM links WHERE card IN shown ORDER BY kind,target"
                ),
                params![task],
                |r| {
                    Ok(BoardLink {
                        kind: r.get(1)?,
                        target: r.get(2)?,
                    })
                },
            )?,
        })
    }

    fn fill(&mut self, card: &mut BoardCard) {
        fn take<T>(map: &mut HashMap<String, Vec<T>>, card: &str) -> Vec<T> {
            map.remove(card).unwrap_or_default()
        }
        let id = card.id.as_str();
        card.previous_keys = take(&mut self.previous_keys, id);
        card.comments = take(&mut self.comments, id);
        card.activity = take(&mut self.activity, id);
        card.labels = take(&mut self.labels, id);
        card.checklist = take(&mut self.checklist, id);
        card.attachments = take(&mut self.attachments, id);
        card.links = take(&mut self.links, id);
    }
}

fn discussion_entry(row: &Row<'_>) -> Result<BoardComment> {
    Ok(BoardComment {
        author: row.get(1)?,
        text: row.get(2)?,
        timestamp_ms: row.get(3)?,
        id: row.get(4)?,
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
