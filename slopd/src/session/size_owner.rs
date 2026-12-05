//! Which client connection may set a shared terminal's size.
//!
//! The connection that last typed into a terminal owns its size; viewing alone never
//! resizes it. With no owner, or once the owner stops watching or disconnects, any
//! viewer may resize, so a lone client behaves as if there were no policy. The socket
//! layer (`api::ws`) mints connection ids and reports input, resize requests and
//! departures; `capture::input` still applies an accepted size.

use crate::session::SessionRuntime;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// One client connection, unique for the daemon's lifetime.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ConnectionId(u64);

impl ConnectionId {
    pub(crate) fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// Size owners by terminal name. A stale entry for a removed terminal only names a
/// connection that already typed there, so it needs no cleanup beyond departure.
#[derive(Default)]
pub(super) struct SizeOwners {
    owners: Mutex<HashMap<String, ConnectionId>>,
}

impl SizeOwners {
    fn owners(&self) -> std::sync::MutexGuard<'_, HashMap<String, ConnectionId>> {
        self.owners.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn claim(&self, name: &str, connection: ConnectionId) {
        let mut owners = self.owners();
        if owners.get(name) != Some(&connection) {
            owners.insert(name.to_owned(), connection);
        }
    }

    fn may_resize(&self, name: &str, connection: ConnectionId) -> bool {
        self.owners()
            .get(name)
            .is_none_or(|owner| *owner == connection)
    }

    fn release(&self, name: &str, connection: ConnectionId) {
        let mut owners = self.owners();
        if owners.get(name) == Some(&connection) {
            owners.remove(name);
        }
    }

    fn release_all(&self, connection: ConnectionId) {
        self.owners().retain(|_, owner| *owner != connection);
    }
}

impl SessionRuntime {
    /// Input from `connection` makes it the terminal's size owner.
    pub(crate) fn claim_terminal_size(&self, name: &str, connection: ConnectionId) {
        self.size_owners.claim(name, connection);
    }

    /// Whether a resize from `connection` may change the terminal.
    pub(crate) fn may_resize_terminal(&self, name: &str, connection: ConnectionId) -> bool {
        self.size_owners.may_resize(name, connection)
    }

    /// The connection stopped watching the terminal; any viewer may size it again.
    pub(crate) fn release_terminal_size(&self, name: &str, connection: ConnectionId) {
        self.size_owners.release(name, connection);
    }

    /// The connection closed; release every terminal it owned.
    pub(crate) fn release_terminal_sizes(&self, connection: ConnectionId) {
        self.size_owners.release_all(connection);
    }
}

#[cfg(test)]
#[path = "size_owner_tests.rs"]
mod tests;
