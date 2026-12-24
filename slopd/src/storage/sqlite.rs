//! The connection slot of the SQLite stores (boards, workspace events, decisions). Each store
//! owns its path, pragmas and schema.
use rusqlite::Connection;
use std::sync::{Mutex, MutexGuard};

/// A connection slot. A panic mid-transaction drops the connection; the next call reopens it.
pub(crate) fn connection(slot: &Mutex<Option<Connection>>) -> MutexGuard<'_, Option<Connection>> {
    slot.lock().unwrap_or_else(|poisoned| {
        let mut slot = poisoned.into_inner();
        *slot = None;
        slot
    })
}
