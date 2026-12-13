//! Agent and task notifications: global channel policy, the pending (persistent) list,
//! and which connection raises system notifications.
//! Sessions and tasks report events here; the WebSocket layer projects the OS flag per
//! connection and clients apply their own focus and permission rules.

mod store;

use super::{Event, EventPublisher};
use crate::config::{NotificationSettings, NotifyChannels};
use crate::session::ConnectionId;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use store::{Store, Stored};

/// Most pending notifications kept; the oldest give way.
const MAX_PENDING: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotificationKind {
    TurnEnded,
    NeedsInput,
    TaskDone,
    TaskFailed,
    SessionDied,
}

crate::wire_enum!(NotificationKind, {
    NotificationKind::TurnEnded => crate::shared::protocol::enums::notification_kind::TURN_ENDED,
    NotificationKind::NeedsInput => crate::shared::protocol::enums::notification_kind::NEEDS_INPUT,
    NotificationKind::TaskDone => crate::shared::protocol::enums::notification_kind::TASK_DONE,
    NotificationKind::TaskFailed => crate::shared::protocol::enums::notification_kind::TASK_FAILED,
    NotificationKind::SessionDied => crate::shared::protocol::enums::notification_kind::SESSION_DIED,
});

impl NotificationKind {
    fn channels(self, settings: &NotificationSettings) -> NotifyChannels {
        match self {
            Self::TurnEnded => settings.turn_ended,
            Self::NeedsInput => settings.needs_input,
            Self::TaskDone => settings.task_done,
            Self::TaskFailed => settings.task_failed,
            Self::SessionDied => settings.session_died,
        }
    }

    /// Events that wait on the user stay until seen; completions are only shown.
    fn persistent(self) -> bool {
        matches!(
            self,
            Self::NeedsInput | Self::TaskFailed | Self::SessionDied
        )
    }
}

/// What a source reports. Policy decides channels and persistence.
#[derive(Debug, Clone)]
pub(crate) struct NotificationDraft {
    pub(crate) kind: NotificationKind,
    pub(crate) session: String,
    pub(crate) title: String,
    pub(crate) body: String,
    pub(crate) task_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct NotificationView {
    pub(crate) id: u64,
    pub(crate) kind: NotificationKind,
    pub(crate) session: String,
    pub(crate) title: String,
    pub(crate) body: String,
    pub(crate) persistent: bool,
    pub(crate) in_app: bool,
    pub(crate) os: bool,
    pub(crate) at_ms: u64,
    pub(crate) task_id: String,
}

#[derive(Default)]
struct State {
    next_id: u64,
    pending: Vec<NotificationView>,
    os_owner: OsOwner,
}

/// The connections able to raise system notifications, most recently focused last; the
/// last one owns the OS channel. A client that cannot show them (no permission, a phone
/// browser) never takes ownership, so it cannot swallow them for a capable one; one that
/// reports losing the ability hands ownership down the list. With no capable connection
/// every client may try.
#[derive(Default)]
struct OsOwner {
    capable: Vec<ConnectionId>,
}

impl OsOwner {
    fn report(&mut self, connection: ConnectionId, focused: bool, can_notify: bool) {
        let known = self.capable.iter().position(|&id| id == connection);
        match (can_notify, focused, known) {
            (false, _, Some(index)) => {
                self.capable.remove(index);
            }
            (true, true, known) => {
                if let Some(index) = known {
                    self.capable.remove(index);
                }
                self.capable.push(connection);
            }
            // Capable but never focused here: the owner when nobody holds it, otherwise
            // the fallback once every focused one reports it can no longer notify.
            (true, false, None) => self.capable.insert(0, connection),
            (false, _, None) | (true, false, Some(_)) => {}
        }
    }

    /// A departing owner clears the order, so every client may try again. Its client
    /// usually comes back under a new id (suspend, network blip, daemon restart) and,
    /// still blurred, reports as a capable unknown connection; handing ownership down
    /// the list would give it to a stale tab elsewhere instead.
    fn disconnected(&mut self, connection: ConnectionId) {
        if self.capable.last() == Some(&connection) {
            self.capable.clear();
        } else {
            self.capable.retain(|&id| id != connection);
        }
    }

    fn delivers(&self, connection: ConnectionId) -> bool {
        self.capable.last().is_none_or(|&owner| owner == connection)
    }
}

/// Cloned handles share one state. Publication happens under the state lock, so
/// `Attention` snapshots reach every socket in the order their changes committed.
#[derive(Clone)]
pub(crate) struct Notifications(Arc<Inner>);

struct Inner {
    events: EventPublisher,
    state: Mutex<State>,
    /// Pending notifications survive daemon restarts here; None keeps them in memory.
    store: Option<Store>,
}

impl Notifications {
    /// In memory only, for tests.
    #[cfg(test)]
    pub(crate) fn new(events: EventPublisher) -> Self {
        Self::build(events, None)
    }

    /// Load the pending list kept at `path`, and keep it there after each change.
    pub(crate) fn persisted(path: PathBuf, events: EventPublisher) -> Self {
        Self::build(events, Some(path))
    }

    fn build(events: EventPublisher, path: Option<PathBuf>) -> Self {
        let stored = path.as_deref().map(store::load).unwrap_or_default();
        let state = State {
            next_id: stored.next_id,
            pending: stored.pending,
            os_owner: OsOwner::default(),
        };
        Self(Arc::new(Inner {
            events,
            state: Mutex::new(state),
            store: path.map(Store::new),
        }))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Publish one event under the global settings. Returns its id, or None when the
    /// settings turn the event off.
    pub(crate) fn raise(
        &self,
        settings: &NotificationSettings,
        draft: NotificationDraft,
    ) -> Option<u64> {
        let channels = draft.kind.channels(settings);
        if !channels.any() {
            return None;
        }
        let mut state = self.state();
        state.next_id = state.next_id.wrapping_add(1);
        // The pending list is the in-app badge; without that channel nothing persists.
        let persistent = draft.kind.persistent() && channels.in_app;
        let view = NotificationView {
            id: state.next_id,
            kind: draft.kind,
            session: draft.session,
            title: draft.title,
            body: draft.body,
            persistent,
            in_app: channels.in_app,
            os: channels.os,
            at_ms: crate::clock::unix_ms(),
            task_id: draft.task_id,
        };
        let id = view.id;
        if persistent {
            // One pending entry per session and kind: the newest replaces the older.
            state
                .pending
                .retain(|old| !(old.session == view.session && old.kind == view.kind));
            state.pending.push(view.clone());
            let excess = state.pending.len().saturating_sub(MAX_PENDING);
            state.pending.drain(..excess);
            self.publish_pending(&state);
        }
        self.0
            .events
            .emit(Event::Notification { notification: view });
        Some(id)
    }

    /// Remove the given ids, and every notification of `session` when it is given.
    /// Returns what was removed.
    pub(crate) fn dismiss(&self, ids: &[u64], session: Option<&str>) -> Vec<NotificationView> {
        self.remove(|view| ids.contains(&view.id) || session == Some(view.session.as_str()))
    }

    /// Session states that ended: a restarted session is no longer dead, a stopped one
    /// no longer waits for input. Task results outlive their worker sessions.
    pub(crate) fn clear_kinds(&self, session: &str, kinds: &[NotificationKind]) {
        self.remove(|view| view.session == session && kinds.contains(&view.kind));
    }

    /// Returns what was removed.
    fn remove(&self, matches: impl Fn(&NotificationView) -> bool) -> Vec<NotificationView> {
        let mut state = self.state();
        let (removed, kept) = std::mem::take(&mut state.pending)
            .into_iter()
            .partition::<Vec<_>, _>(|view| matches(view));
        state.pending = kept;
        if !removed.is_empty() {
            self.publish_pending(&state);
        }
        removed
    }

    fn publish_pending(&self, state: &State) {
        if let Some(store) = &self.0.store {
            store.save(Stored {
                next_id: state.next_id,
                pending: state.pending.clone(),
            });
        }
        self.0.events.emit(Event::Attention {
            pending: state.pending.clone(),
        });
    }

    /// Blocking: wait for the pending list to reach the disk, for at most `limit`.
    pub(crate) fn flush(&self, limit: std::time::Duration) -> bool {
        self.0.store.as_ref().is_none_or(|store| store.flush(limit))
    }

    pub(crate) fn pending(&self) -> Vec<NotificationView> {
        self.state().pending.clone()
    }

    /// The most recently focused connection that can show system notifications raises
    /// them. Losing focus keeps it the owner: an unfocused window is when they matter
    /// most. Reporting that it can no longer show them hands ownership back.
    pub(crate) fn focus(&self, connection: ConnectionId, focused: bool, can_notify: bool) {
        self.state()
            .os_owner
            .report(connection, focused, can_notify);
    }

    pub(crate) fn disconnected(&self, connection: ConnectionId) {
        self.state().os_owner.disconnected(connection);
    }

    pub(crate) fn delivers_os(&self, connection: ConnectionId) -> bool {
        self.state().os_owner.delivers(connection)
    }
}

#[cfg(test)]
#[path = "notifications_tests.rs"]
mod tests;
