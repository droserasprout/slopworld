//! Agent and task notifications: global channel policy, the pending (persistent) list,
//! and which connection raises system notifications.
//! Sessions and tasks report events here; the WebSocket layer projects the OS flag per
//! connection and clients apply their own focus and permission rules.

use super::{Event, EventPublisher};
use crate::config::{NotificationSettings, NotifyChannels};
use crate::session::ConnectionId;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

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
    /// The connection that reported focus most recently. None lets every client notify.
    os_owner: Option<ConnectionId>,
}

/// Cloned handles share one state. Publication happens under the state lock, so
/// `Attention` snapshots reach every socket in the order their changes committed.
#[derive(Clone)]
pub(crate) struct Notifications(Arc<Inner>);

struct Inner {
    events: EventPublisher,
    state: Mutex<State>,
    /// Pending notifications survive daemon restarts here; None keeps them in memory.
    store: Option<PathBuf>,
}

/// What `store` holds: the pending list and the id counter, so ids stay unique.
#[derive(Default, Serialize, Deserialize)]
struct Stored {
    next_id: u64,
    pending: Vec<NotificationView>,
}

impl Notifications {
    /// In memory only, for tests.
    #[cfg(test)]
    pub(crate) fn new(events: EventPublisher) -> Self {
        Self::build(events, None)
    }

    /// Load the pending list kept at `path`, and keep it there after each change. An
    /// unreadable file starts empty: notifications are not worth refusing to start over.
    pub(crate) fn persisted(path: PathBuf, events: EventPublisher) -> Self {
        Self::build(events, Some(path))
    }

    fn build(events: EventPublisher, store: Option<PathBuf>) -> Self {
        let stored = store.as_deref().map(load).unwrap_or_default();
        let state = State {
            next_id: stored.next_id,
            pending: stored.pending,
            os_owner: None,
        };
        Self(Arc::new(Inner {
            events,
            state: Mutex::new(state),
            store,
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
        if let Some(path) = &self.0.store {
            save(path, state);
        }
        self.0.events.emit(Event::Attention {
            pending: state.pending.clone(),
        });
    }

    pub(crate) fn pending(&self) -> Vec<NotificationView> {
        self.state().pending.clone()
    }

    /// The most recently focused connection raises system notifications. Losing focus
    /// keeps it the owner: an unfocused window is when they matter most.
    pub(crate) fn focus(&self, connection: ConnectionId, focused: bool) {
        if focused {
            self.state().os_owner = Some(connection);
        }
    }

    pub(crate) fn disconnected(&self, connection: ConnectionId) {
        let mut state = self.state();
        if state.os_owner == Some(connection) {
            state.os_owner = None;
        }
    }

    pub(crate) fn delivers_os(&self, connection: ConnectionId) -> bool {
        self.state()
            .os_owner
            .is_none_or(|owner| owner == connection)
    }
}

fn load(path: &std::path::Path) -> Stored {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Stored::default(),
        Err(error) => {
            tracing::warn!("reading {}: {error}", path.display());
            return Stored::default();
        }
    };
    serde_json::from_slice(&bytes).unwrap_or_else(|error| {
        tracing::warn!("reading {}: {error}", path.display());
        Stored::default()
    })
}

/// Under the state lock, so writes land in commit order. Failure keeps the memory copy.
fn save(path: &std::path::Path, state: &State) {
    let stored = Stored {
        next_id: state.next_id,
        pending: state.pending.clone(),
    };
    let written = serde_json::to_string(&stored)
        .map_err(anyhow::Error::from)
        .and_then(|text| crate::paths::write_atomic(path, &text, Some(0o600)));
    if let Err(error) = written {
        tracing::warn!("saving {}: {error:#}", path.display());
    }
}

#[cfg(test)]
#[path = "notifications_tests.rs"]
mod tests;
