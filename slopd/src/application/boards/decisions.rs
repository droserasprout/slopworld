//! The board side of the Inbox: cards a decision is about (`card:KEY` references) and the
//! activity row an answer leaves on them. `application::inbox` decides what to write.
use super::{Access, Store, edits::find_card};
use anyhow::Result;
use rusqlite::params;

/// A live card a decision names: its current key and title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DecisionCard {
    pub(crate) key: String,
    pub(crate) title: String,
}

impl Store {
    /// Each reference (an ID, key or former key) on the project's board, in order; None
    /// where the board has no such card.
    pub(crate) async fn decision_cards(
        &self,
        projects: Vec<(String, String)>,
        board: String,
        references: Vec<String>,
    ) -> Result<Vec<Option<DecisionCard>>> {
        self.transaction(projects, Access::Read, move |tx, _| {
            let mut cards = Vec::with_capacity(references.len());
            for reference in &references {
                let card = match find_card(tx, &board, reference)? {
                    Some(id) => Some(tx.query_row(
                        "SELECT public_key, title FROM cards WHERE id=?",
                        [&id],
                        |r| {
                            Ok(DecisionCard {
                                key: r.get(0)?,
                                title: r.get(1)?,
                            })
                        },
                    )?),
                    None => None,
                };
                cards.push(card);
            }
            Ok(cards)
        })
        .await
    }

    /// Record `text` as activity by `author` on each named card of the project's board, in
    /// one transaction. Cards removed since the ask are skipped. Returns how many it wrote.
    pub(crate) async fn record_decision(
        &self,
        projects: Vec<(String, String)>,
        board: String,
        references: Vec<String>,
        author: String,
        text: String,
    ) -> Result<usize> {
        self.transaction(projects, Access::Write, move |tx, _| {
            let mut written = 0;
            for reference in &references {
                if let Some(card) = find_card(tx, &board, reference)? {
                    written += tx.execute(
                        "INSERT INTO card_activity(card,author,text,timestamp_ms)
                         VALUES(?,?,?,CAST(unixepoch('subsec')*1000 AS INTEGER))",
                        params![card, author, text],
                    )?;
                }
            }
            Ok(written)
        })
        .await
    }
}

#[cfg(test)]
#[path = "decisions_tests.rs"]
mod tests;
