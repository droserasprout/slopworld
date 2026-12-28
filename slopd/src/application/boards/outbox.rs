//! The board outbox: typed flow events for card changes, written into `flow_events` in the
//! same transaction as the edit, so a rolled-back edit leaves no event and a committed one
//! cannot lose its event. `edits` decides which changes happened and names them with
//! [`Change`]; this module resolves card and column references, attributes the editor's
//! [`Actor`] and writes the rows. The table encoding is `application::flow_events::outbox`.
//! Payloads hold identities and small values (labels, link targets), never card text.
use super::Store;
use crate::application::flow_events::outbox::{self, BOARD_TABLE};
use crate::flows::events::{
    Actor, CardRef, ColumnRef, EventKind, EventSource, NewEvent, Outbox, WorkspaceEvent,
};
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Transaction};

/// A card change an edit made, before its references are resolved.
#[derive(Debug)]
pub(super) enum Change {
    Created {
        column: String,
    },
    Moved {
        from: String,
        to: String,
    },
    Assigned {
        to: String,
    },
    Labeled {
        added: Vec<String>,
        removed: Vec<String>,
    },
    Commented {
        comment: i64,
    },
    Checked {
        item: i64,
        done: bool,
    },
    Linked {
        kind: String,
        target: String,
        added: bool,
    },
    Updated {
        field: &'static str,
    },
    Archived {
        restored: bool,
    },
    /// Resolved before the card row goes: see [`removed`].
    Removed(CardRef),
}

/// The changes one edit made, in order, each with the card it changed.
#[derive(Debug, Default)]
pub(super) struct Changes(Vec<(String, Change)>);

impl Changes {
    pub(super) fn push(&mut self, card: &str, change: Change) {
        self.0.push((card.to_owned(), change));
    }

    /// Writes one event per change into the outbox, inside the edit's transaction.
    pub(super) fn record(self, tx: &Transaction<'_>, board: &str, actor: &Actor) -> Result<()> {
        let cause = Actor::run_label(&actor.label());
        let at_ms = crate::clock::unix_ms();
        for (card, change) in self.0 {
            let kind = kind(tx, &card, change)?;
            let event = NewEvent {
                project: board.to_owned(),
                actor: actor.clone(),
                cause: cause.clone(),
                at_ms,
                kind,
            };
            outbox::insert(tx, BOARD_TABLE, &event)?;
        }
        Ok(())
    }
}

/// The reference of a card about to be deleted.
pub(super) fn removed(tx: &Transaction<'_>, card: &str) -> Result<Change> {
    Ok(Change::Removed(card_ref(tx, card)?))
}

fn kind(tx: &Transaction<'_>, card: &str, change: Change) -> Result<EventKind> {
    if let Change::Removed(card) = change {
        return Ok(EventKind::CardRemoved { card });
    }
    let card = card_ref(tx, card)?;
    Ok(match change {
        Change::Created { column } => EventKind::CardCreated {
            card,
            column: column_ref(tx, &column)?,
        },
        Change::Moved { from, to } => EventKind::CardMoved {
            card,
            from: column_ref(tx, &from)?,
            to: column_ref(tx, &to)?,
        },
        Change::Assigned { to } => EventKind::CardAssigned {
            card,
            to: (!to.is_empty()).then_some(to),
        },
        Change::Labeled { added, removed } => EventKind::CardLabeled {
            card,
            added,
            removed,
        },
        Change::Commented { comment } => EventKind::CardCommented { card, comment },
        Change::Checked { item, done } => EventKind::CardChecked { card, item, done },
        Change::Linked {
            kind,
            target,
            added,
        } => EventKind::CardLinked {
            card,
            link_kind: kind,
            target,
            added,
        },
        Change::Updated { field } => EventKind::CardUpdated {
            card,
            fields: vec![field.to_owned()],
        },
        Change::Archived { restored } => EventKind::CardArchived { card, restored },
        Change::Removed(card) => EventKind::CardRemoved { card },
    })
}

fn card_ref(tx: &Transaction<'_>, card: &str) -> Result<CardRef> {
    Ok(tx
        .prepare_cached(
            "SELECT cards.id,cards.public_key,columns.board FROM cards
             JOIN columns ON columns.id=cards.col WHERE cards.id=?",
        )?
        .query_row([card], |r| {
            Ok(CardRef {
                id: r.get(0)?,
                key: r.get(1)?,
                board: r.get(2)?,
            })
        })?)
}

/// A column with its role; a column removed in the same edit keeps only its ID.
fn column_ref(tx: &Transaction<'_>, column: &str) -> Result<ColumnRef> {
    let found = tx
        .prepare_cached(
            "SELECT columns.name,column_roles.role,
                 (SELECT other.role FROM column_roles other WHERE other.board=columns.board
                  AND other.col!=columns.id AND other.role=lower(columns.name))
             FROM columns
             LEFT JOIN column_roles ON column_roles.col=columns.id WHERE columns.id=?",
        )?
        .query_row([column], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?;
    let (name, role, shadowed) = found.unwrap_or_default();
    Ok(ColumnRef {
        id: column.to_owned(),
        name,
        role,
        shadowed,
    })
}

/// The highest sequence the outbox has issued, so a caller can tell whether a
/// transaction wrote events.
pub(super) fn last_seq(tx: &Connection) -> Result<i64> {
    Ok(tx
        .prepare_cached("SELECT COALESCE((SELECT seq FROM sqlite_sequence WHERE name=?),0)")?
        .query_row([BOARD_TABLE], |r| r.get(0))?)
}

/// Reads the board outbox for the engine, on the store's writer connection.
#[derive(Clone)]
pub(crate) struct BoardOutbox {
    pub(super) store: Store,
}

impl BoardOutbox {
    /// The last sequence written: a flow's `wait_event` waits for events after it.
    pub(crate) fn last_seq(&self) -> Result<i64> {
        self.store.blocking(last_seq)
    }

    /// Retention (see `flow_events::outbox::cap`); the maintenance loop calls it.
    pub(crate) fn cap(&self, keep: i64, before_ms: u64) -> Result<usize> {
        self.store
            .blocking(|db| outbox::cap(db, BOARD_TABLE, keep, before_ms))
    }
}

impl EventSource for BoardOutbox {
    fn outbox(&self) -> Outbox {
        Outbox::Board
    }

    fn read_after(&self, after: i64, limit: usize) -> Result<Vec<WorkspaceEvent>> {
        self.store
            .blocking(|db| outbox::read_after(db, BOARD_TABLE, Outbox::Board, after, limit))
    }
}
