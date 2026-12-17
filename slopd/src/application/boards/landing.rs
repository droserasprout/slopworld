//! The board side of landing a worktree: the live cards linked to it, with what land's
//! readiness checks (open checklist items, linked tasks, the reviewed head), and the
//! record land leaves on them. `application/landing.rs` decides what blocks.
use super::{Editor, Store};
use crate::shared::wire::BoardEdit;
use anyhow::Result;
use rusqlite::{Transaction, params};

/// A live card with a worktree link to the checkout being landed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LandingCard {
    pub(crate) id: String,
    pub(crate) key: String,
    pub(crate) board: String,
    /// Unchecked checklist items, in order.
    pub(crate) open_items: Vec<String>,
    /// IDs of the tasks the card links.
    pub(crate) tasks: Vec<String>,
    /// The worktree HEAD pinned when the card last entered review; empty when unpinned.
    pub(crate) reviewed_head: String,
    /// The card is in its board's done-role column.
    pub(crate) done: bool,
    /// The board's done-role column; empty when the board has none.
    pub(crate) done_column: String,
}

/// Cards on active boards linked to the worktree by any form a link may hold (`forms`:
/// its ID, name and path). Pins are keyed by the worktree ID.
pub(super) fn read(
    tx: &Transaction<'_>,
    worktree: &str,
    forms: &[String],
) -> Result<Vec<LandingCard>> {
    let forms = serde_json::Value::from(forms).to_string();
    let mut cards: Vec<LandingCard> = tx
        .prepare_cached(
            "SELECT DISTINCT cards.id,cards.public_key,columns.board,
                 COALESCE(column_roles.role,'')='done',
                 COALESCE((SELECT head FROM reviewed_heads WHERE card=cards.id AND worktree=?1),''),
                 COALESCE((SELECT col FROM column_roles done WHERE done.board=columns.board
                     AND done.role='done'),'')
             FROM links JOIN cards ON cards.id=links.card JOIN columns ON columns.id=cards.col
             JOIN boards ON boards.id=columns.board
             LEFT JOIN column_roles ON column_roles.col=cards.col
             WHERE links.kind='worktree' AND links.target IN (SELECT value FROM json_each(?2))
             AND cards.archived_ms=0 AND boards.archived=0
             ORDER BY cards.public_key",
        )?
        .query_map(params![worktree, forms], |r| {
            Ok(LandingCard {
                id: r.get(0)?,
                key: r.get(1)?,
                board: r.get(2)?,
                done: r.get(3)?,
                reviewed_head: r.get(4)?,
                done_column: r.get(5)?,
                ..LandingCard::default()
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    for card in &mut cards {
        card.open_items = tx
            .prepare_cached(
                "SELECT text FROM checklist_items WHERE card=? AND done=0 ORDER BY sequence",
            )?
            .query_map([&card.id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        card.tasks = tx
            .prepare_cached(
                "SELECT target FROM links WHERE card=? AND kind='task' ORDER BY target",
            )?
            .query_map([&card.id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
    }
    Ok(cards)
}

impl Store {
    pub(crate) async fn landing_cards(
        &self,
        projects: Vec<(String, String)>,
        worktree: String,
        forms: Vec<String>,
    ) -> Result<Vec<LandingCard>> {
        self.transaction(projects, super::Access::Read, move |tx, _| {
            read(tx, &worktree, &forms)
        })
        .await
    }

    /// Comment on a landed card, when `comment` is set, then move it to its board's
    /// done-role column unless it is there. Each edit is its own transaction, as a
    /// person's would be; the first failure stops this card's record.
    pub(crate) async fn record_landing(
        &self,
        projects: Vec<(String, String)>,
        card: &LandingCard,
        author: &str,
        comment: Option<String>,
    ) -> Result<()> {
        let edit = |action: &str| BoardEdit {
            action: action.into(),
            board: card.board.clone(),
            card: card.id.clone(),
            ..BoardEdit::default()
        };
        let editor = || Editor {
            author: author.to_owned(),
            worktrees: Vec::new(),
        };
        if let Some(text) = comment {
            let comment = BoardEdit {
                text,
                ..edit("comment")
            };
            self.run(projects.clone(), Some((comment, editor())))
                .await?;
        }
        if !card.done && !card.done_column.is_empty() {
            let moved = BoardEdit {
                column: card.done_column.clone(),
                ..edit("move-card")
            };
            self.run(projects, Some((moved, editor()))).await?;
        }
        Ok(())
    }

    /// Comments on the live cards that link the task, moving none (D4): the finish
    /// gate's verdict. The first failure stops.
    pub(crate) async fn comment_task_cards(
        &self,
        projects: Vec<(String, String)>,
        task: String,
        author: &str,
        text: &str,
    ) -> Result<usize> {
        let cards: Vec<(String, String)> = self
            .transaction(projects.clone(), super::Access::Read, move |tx, _| {
                tx.prepare_cached(
                    "SELECT DISTINCT columns.board,cards.id FROM links
                     JOIN cards ON cards.id=links.card JOIN columns ON columns.id=cards.col
                     JOIN boards ON boards.id=columns.board
                     WHERE links.kind='task' AND links.target=?
                     AND cards.archived_ms=0 AND boards.archived=0
                     ORDER BY cards.public_key",
                )?
                .query_map([&task], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()
                .map_err(Into::into)
            })
            .await?;
        for (board, card) in &cards {
            let comment = BoardEdit {
                action: "comment".into(),
                board: board.clone(),
                card: card.clone(),
                text: text.to_owned(),
                ..BoardEdit::default()
            };
            let editor = Editor {
                author: author.to_owned(),
                worktrees: Vec::new(),
            };
            self.run(projects.clone(), Some((comment, editor))).await?;
        }
        Ok(cards.len())
    }
}
