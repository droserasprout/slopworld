//! Read the ordered board tree inside the same transaction as its mutation. A read costs
//! a fixed number of queries: each level and each card detail table is read once and
//! grouped by its owner.
use crate::shared::wire::{
    BoardAttachment, BoardCard, BoardCatalog, BoardCheckItem, BoardColumn, BoardComment, BoardLink,
    ProjectBoard,
};
use rusqlite::{Params, Result, Row, Transaction, params, types::Value};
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

/// Which cards a read shows and how much of each. Every visible board and column is
/// listed unless `task` is set.
#[derive(Clone, Copy, Default)]
pub(crate) struct Filter<'a> {
    /// Only cards linked to this task, and the columns and boards that hold them.
    pub(crate) task: Option<&'a str>,
    /// Archived cards too, under their columns' `archived_cards`.
    pub(crate) archived: bool,
    /// Only these cards, by ID: a reference read or an edit's reply.
    pub(crate) cards: Option<&'a [String]>,
    /// With `cards`, summaries of the cards they link to as well: a reference read.
    pub(crate) linked: bool,
    /// Only the cards of this board, by ID: a board edit's reply.
    pub(crate) board: Option<&'a str>,
    /// Only these boards, by ID: what an agent's permissions show it.
    pub(crate) visible: Option<&'a [String]>,
    /// A delta read: only cards changed after this revision counter, plus every
    /// column's card order.
    pub(crate) changed_since: Option<i64>,
    /// Leave out comments and activity; `comment_count` still counts the comments.
    pub(crate) summary: bool,
}

impl Filter<'_> {
    fn json(list: Option<&[String]>) -> Option<String> {
        list.map(|items| serde_json::Value::from(items).to_string())
    }
}

pub(super) fn read(tx: &Transaction<'_>) -> Result<BoardCatalog> {
    read_filtered(tx, Filter::default())
}

/// The IDs of the cards that references name: an ID, a current key or an earlier key,
/// keys matched case-insensitively. Hidden boards are skipped later, by the read.
pub(super) fn resolve(tx: &Transaction<'_>, references: &[String]) -> Result<Vec<String>> {
    let list = serde_json::Value::from(references).to_string();
    rows(
        tx,
        "SELECT id FROM cards WHERE id IN (SELECT value FROM json_each(?1))
         UNION SELECT id FROM cards WHERE public_key COLLATE NOCASE IN (SELECT value FROM json_each(?1))
         UNION SELECT card FROM card_key_aliases WHERE public_key COLLATE NOCASE IN (SELECT value FROM json_each(?1))",
        [list],
        |r| r.get(0),
    )
}

/// The cards a read shows, as a `WITH shown(id,discussed)` clause that every card query
/// starts with, and its bound values. Each filter adds its indexed `IN` clause only when
/// set, so a narrow read (one card, a task's cards, a delta) never scans the board.
/// `discussed` marks the cards whose comments and activity the read carries: the picked
/// ones, as the cards they link to come as summaries, or every shown card.
struct Shown {
    with: String,
    values: Vec<(&'static str, Value)>,
}

impl Shown {
    fn new(filter: &Filter<'_>) -> Self {
        let mut with = String::from("WITH shown(id,discussed) AS (SELECT cards.id,");
        let mut values = Vec::new();
        with.push_str(if filter.cards.is_some() {
            "cards.id IN (SELECT value FROM json_each(:cards))"
        } else {
            "1"
        });
        with.push_str(
            " FROM cards JOIN columns ON columns.id=cards.col
             JOIN boards ON boards.id=columns.board WHERE boards.archived!=2",
        );
        if !filter.archived {
            with.push_str(" AND cards.archived_ms=0");
        }
        if let Some(task) = filter.task {
            with.push_str(
                " AND cards.id IN (SELECT card FROM links WHERE kind='task' AND target=:task)",
            );
            values.push((":task", Value::Text(task.into())));
        }
        if let Some(cards) = Filter::json(filter.cards) {
            with.push_str(if filter.linked {
                " AND cards.id IN (SELECT value FROM json_each(:cards) UNION
                  SELECT target FROM links WHERE kind='card'
                  AND card IN (SELECT value FROM json_each(:cards)))"
            } else {
                " AND cards.id IN (SELECT value FROM json_each(:cards))"
            });
            values.push((":cards", Value::Text(cards)));
        }
        if let Some(board) = filter.board {
            with.push_str(" AND boards.id=:board");
            values.push((":board", Value::Text(board.into())));
        }
        if let Some(visible) = Filter::json(filter.visible) {
            with.push_str(" AND boards.id IN (SELECT value FROM json_each(:visible))");
            values.push((":visible", Value::Text(visible)));
        }
        if let Some(since) = filter.changed_since {
            with.push_str(" AND cards.changed>:since");
            values.push((":since", Value::Integer(since)));
        }
        with.push_str(") ");
        Self { with, values }
    }

    /// Rows of a card query that selects from `shown`.
    fn rows<T>(
        &self,
        tx: &Transaction<'_>,
        query: &str,
        read: impl FnMut(&Row<'_>) -> Result<T>,
    ) -> Result<Vec<T>> {
        let args: Vec<(&str, &dyn rusqlite::ToSql)> = self
            .values
            .iter()
            .map(|(name, value)| (*name, value as &dyn rusqlite::ToSql))
            .collect();
        rows(tx, &format!("{}{query}", self.with), args.as_slice(), read)
    }

    /// Card query rows keyed by their first column, in query order within each key.
    fn grouped<T>(
        &self,
        tx: &Transaction<'_>,
        query: &str,
        mut read: impl FnMut(&Row<'_>) -> Result<T>,
    ) -> Result<HashMap<String, Vec<T>>> {
        let mut groups: HashMap<String, Vec<T>> = HashMap::new();
        for (owner, item) in self.rows(tx, query, |r| Ok((r.get(0)?, read(r)?)))? {
            groups.entry(owner).or_default().push(item);
        }
        Ok(groups)
    }
}

pub(super) fn read_filtered(tx: &Transaction<'_>, filter: Filter<'_>) -> Result<BoardCatalog> {
    let shown = Shown::new(&filter);
    let visible = &Filter::json(filter.visible);
    let mut boards = rows(
        tx,
        "SELECT id,name,archived,prefix FROM boards WHERE archived!=2
         AND (?1 IS NULL OR id IN (SELECT value FROM json_each(?1)))
         ORDER BY archived,id!='root',name,id",
        [visible],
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
        "SELECT columns.board,columns.id,columns.name,COALESCE(column_roles.role,'') FROM columns
         JOIN boards ON boards.id=columns.board
         LEFT JOIN column_roles ON column_roles.col=columns.id WHERE boards.archived!=2
         AND (?1 IS NULL OR boards.id IN (SELECT value FROM json_each(?1)))
         ORDER BY columns.position,columns.id",
        [visible],
        |r| {
            Ok(BoardColumn {
                id: r.get(1)?,
                name: r.get(2)?,
                role: r.get(3)?,
                ..Default::default()
            })
        },
    )?;
    let mut cards = shown.grouped(
        tx,
        "SELECT col,id,title,description,assignee,public_key,priority,archived_ms,created_ms,updated_ms FROM cards
             WHERE id IN (SELECT id FROM shown) ORDER BY archived_ms DESC,position,id",
        |r| {
            Ok(BoardCard {
                id: r.get(1)?,
                title: r.get(2)?,
                description: r.get(3)?,
                assignee: r.get(4)?,
                key: r.get(5)?,
                priority: r.get(6)?,
                archived_ms: r.get(7)?,
                created_ms: r.get(8)?,
                updated_ms: r.get(9)?,
                ..Default::default()
            })
        },
    )?;
    let mut order = match filter.changed_since {
        Some(_) => card_order(tx, filter.archived, visible)?,
        None => HashMap::new(),
    };
    let mut details = CardDetails::read(
        tx,
        &shown,
        filter.summary,
        filter.cards.is_some() && filter.linked,
    )?;
    for board in &mut boards {
        board.columns = columns.remove(&board.id).unwrap_or_default();
        for column in &mut board.columns {
            // Archived cards come first, newest first; the board's cards follow in place.
            let mut held = cards.remove(&column.id).unwrap_or_default();
            for card in &mut held {
                details.fill(card);
            }
            let live = held.iter().position(|card| card.archived_ms == 0);
            column.cards = held.split_off(live.unwrap_or(held.len()));
            column.archived_cards = held;
            if let Some((live, archived)) = order.remove(&column.id) {
                column.card_ids = live;
                column.archived_card_ids = archived;
            }
        }
    }
    if filter.task.is_some() {
        for board in &mut boards {
            board
                .columns
                .retain(|column| !column.cards.is_empty() || !column.archived_cards.is_empty());
        }
        boards.retain(|board| !board.columns.is_empty());
    }
    Ok(BoardCatalog {
        boards,
        delta: filter.changed_since.is_some(),
        summary: filter.summary,
        ..Default::default()
    })
}

/// A column's live card IDs and archived card IDs, each in display order.
type Places = (Vec<String>, Vec<String>);

/// Every shown column's cards by ID, in display order: live cards, then archived ones
/// newest first when the read shows them. A delta reply's reader places held cards by it.
fn card_order(
    tx: &Transaction<'_>,
    archived: bool,
    visible: &Option<String>,
) -> Result<HashMap<String, Places>> {
    let mut order: HashMap<String, Places> = HashMap::new();
    let placed = rows(
        tx,
        "SELECT cards.col,cards.id,cards.archived_ms!=0 FROM cards
         JOIN columns ON columns.id=cards.col JOIN boards ON boards.id=columns.board
         WHERE boards.archived!=2 AND (?1 OR cards.archived_ms=0)
         AND (?2 IS NULL OR boards.id IN (SELECT value FROM json_each(?2)))
         ORDER BY cards.archived_ms DESC,cards.position,cards.id",
        params![archived, visible],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, bool>(2)?,
            ))
        },
    )?;
    for (column, card, archived) in placed {
        let (live, gone) = order.entry(column).or_default();
        if archived { gone } else { live }.push(card);
    }
    Ok(order)
}

/// Keys, discussion, metadata and links of every shown card, keyed by card ID.
/// Summary reads leave the discussion maps empty.
struct CardDetails {
    previous_keys: HashMap<String, Vec<String>>,
    comments: HashMap<String, Vec<BoardComment>>,
    comment_counts: HashMap<String, i64>,
    activity: HashMap<String, Vec<BoardComment>>,
    labels: HashMap<String, Vec<String>>,
    checklist: HashMap<String, Vec<BoardCheckItem>>,
    attachments: HashMap<String, Vec<BoardAttachment>>,
    links: HashMap<String, Vec<BoardLink>>,
}

impl CardDetails {
    /// `linked`: some shown cards are links of the picked ones, carried without discussion.
    fn read(tx: &Transaction<'_>, shown: &Shown, summary: bool, linked: bool) -> Result<Self> {
        let discussion = |sql: &str| -> Result<HashMap<String, Vec<BoardComment>>> {
            if summary {
                return Ok(HashMap::new());
            }
            shown.grouped(tx, sql, discussion_entry)
        };
        Ok(Self {
            previous_keys: shown.grouped(
                tx,
                "SELECT aliases.card,aliases.public_key FROM card_key_aliases aliases
                     JOIN cards ON cards.id=aliases.card
                     WHERE aliases.card IN (SELECT id FROM shown) AND aliases.public_key!=cards.public_key
                     ORDER BY aliases.public_key",
                |r| r.get(1),
            )?,
            comments: discussion("SELECT card,author,text,timestamp_ms,sequence FROM comments
                 WHERE card IN (SELECT id FROM shown WHERE discussed) ORDER BY sequence")?,
            // Full reads count the comments they carry; linked cards carry none.
            comment_counts: if summary || linked {
                shown.rows(
                    tx,
                    "SELECT card,count(*) FROM comments WHERE card IN (SELECT id FROM shown) GROUP BY card",
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?
                .into_iter()
                .collect()
            } else {
                HashMap::new()
            },
            activity: discussion("SELECT card,author,text,timestamp_ms,sequence FROM card_activity
                 WHERE card IN (SELECT id FROM shown WHERE discussed) ORDER BY sequence")?,
            labels: shown.grouped(
                tx,
                "SELECT card,label FROM card_labels WHERE card IN (SELECT id FROM shown)
                     ORDER BY label COLLATE NOCASE",
                |r| r.get(1),
            )?,
            checklist: shown.grouped(
                tx,
                "SELECT card,sequence,text,done FROM checklist_items WHERE card IN (SELECT id FROM shown)
                     ORDER BY sequence",
                |r| {
                    Ok(BoardCheckItem {
                        id: r.get(1)?,
                        text: r.get(2)?,
                        done: r.get(3)?,
                    })
                },
            )?,
            attachments: shown.grouped(
                tx,
                "SELECT card,id,name,mime,size,author,timestamp_ms FROM attachments
                     WHERE card IN (SELECT id FROM shown) ORDER BY timestamp_ms,id",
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
            links: shown.grouped(
                tx,
                "SELECT links.card,links.kind,links.target,COALESCE(reviewed_heads.head,'') FROM links
                     LEFT JOIN reviewed_heads ON links.kind='worktree'
                     AND reviewed_heads.card=links.card AND reviewed_heads.worktree=links.target
                     WHERE links.card IN (SELECT id FROM shown) ORDER BY links.kind,links.target",
                |r| {
                    Ok(BoardLink {
                        kind: r.get(1)?,
                        target: r.get(2)?,
                        reviewed_head: r.get(3)?,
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
        card.comment_count = self
            .comment_counts
            .remove(id)
            .unwrap_or_else(|| i64::try_from(card.comments.len()).unwrap_or(i64::MAX));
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
