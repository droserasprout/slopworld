//! The board side of the Inbox: cards a decision is about (`card:KEY` references) and the
//! activity row an answer leaves on them. `application::inbox` decides what to write.
use super::{Access, Store, edits::find_card};
use anyhow::Result;
use rusqlite::params;

/// A live card a decision names: its stable ID, current key and title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DecisionCard {
    pub(crate) id: String,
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
                        "SELECT id, public_key, title FROM cards WHERE id=?",
                        [&id],
                        |r| {
                            Ok(DecisionCard {
                                id: r.get(0)?,
                                key: r.get(1)?,
                                title: r.get(2)?,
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

    /// Record each answer's activity on the cards it names, in one transaction. Cards
    /// removed since the ask are skipped. A (decision, card) pair is written once, however
    /// often it is recorded or named (repeats, a key and its former key), so a restart can
    /// replay answers whose writes may have been lost. A row carries the time the answer
    /// took effect, not the time of writing. Returns how many rows it wrote.
    pub(crate) async fn record_decisions(
        &self,
        projects: Vec<(String, String)>,
        answers: Vec<DecisionActivity>,
    ) -> Result<usize> {
        #[cfg(test)]
        anyhow::ensure!(
            self.failing_decision_writes
                .try_update(
                    std::sync::atomic::Ordering::AcqRel,
                    std::sync::atomic::Ordering::Acquire,
                    |left| left.checked_sub(1),
                )
                .is_err(),
            "injected board write failure"
        );
        self.transaction(projects, Access::Write, move |tx, _| {
            let mut written = 0;
            for answer in &answers {
                for reference in &answer.cards {
                    let Some(card) = find_card(tx, &answer.board, reference)? else {
                        continue;
                    };
                    let first = tx.execute(
                        "INSERT OR IGNORE INTO decision_activity(decision,card) VALUES(?,?)",
                        params![answer.decision, card],
                    )?;
                    if first == 1 {
                        written += tx.execute(
                            "INSERT INTO card_activity(card,author,text,timestamp_ms)
                             VALUES(?,?,?,?)",
                            params![
                                card,
                                answer.author,
                                answer.text,
                                i64::try_from(answer.at_ms).unwrap_or(i64::MAX)
                            ],
                        )?;
                    }
                }
            }
            Ok(written)
        })
        .await
    }
}

/// What one answered decision leaves on the cards of its project's board.
#[derive(Clone, Debug)]
pub(crate) struct DecisionActivity {
    pub(crate) decision: String,
    /// The decision's project, whose board holds the cards.
    pub(crate) board: String,
    /// Card references as asked: IDs, keys or former keys.
    pub(crate) cards: Vec<String>,
    pub(crate) author: String,
    pub(crate) text: String,
    /// When the answer took effect (`AnswerRecord.at_ms`; an expiry's deadline), in Unix
    /// milliseconds: the activity row's time, however late it is written.
    pub(crate) at_ms: u64,
}

#[cfg(test)]
#[path = "decisions_tests.rs"]
mod tests;
