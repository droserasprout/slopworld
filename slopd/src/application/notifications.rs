//! Agent, task and decision notifications: global channel policy, the pending (persistent)
//! list, and which connection raises system notifications.
//! Sessions, tasks and the Inbox (`application::inbox`) report events here; the WebSocket
//! layer projects the OS flag per connection and clients apply their own focus and
//! permission rules. Pending entries of the alert kinds are the Inbox's alerts: they leave
//! when their cause clears or the user dismisses them, never because they were seen.

mod store;

use super::inbox::InboxSignal;
use super::{Event, EventPublisher};
use crate::config::{NotificationSettings, NotifyChannels};
use crate::flows::decisions::Reference;
use crate::session::ConnectionId;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use store::{Store, Stored};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotificationKind {
    TurnEnded,
    NeedsInput,
    TaskDone,
    TaskFailed,
    SessionDied,
    /// A new decision waits in the Inbox; `decision` carries its ID.
    Decision,
    /// A flow told the user something. Nothing clears it but the user's dismissal.
    FlowNotice,
    /// A flow's run failed. Its error does not go away, so only the user's dismissal clears it.
    FlowFailed,
}

crate::wire_enum!(NotificationKind, {
    NotificationKind::TurnEnded => crate::shared::protocol::enums::notification_kind::TURN_ENDED,
    NotificationKind::NeedsInput => crate::shared::protocol::enums::notification_kind::NEEDS_INPUT,
    NotificationKind::TaskDone => crate::shared::protocol::enums::notification_kind::TASK_DONE,
    NotificationKind::TaskFailed => crate::shared::protocol::enums::notification_kind::TASK_FAILED,
    NotificationKind::SessionDied => crate::shared::protocol::enums::notification_kind::SESSION_DIED,
    NotificationKind::Decision => crate::shared::protocol::enums::notification_kind::DECISION,
    NotificationKind::FlowNotice => crate::shared::protocol::enums::notification_kind::FLOW_NOTICE,
    NotificationKind::FlowFailed => crate::shared::protocol::enums::notification_kind::FLOW_FAILED,
});

impl NotificationKind {
    fn channels(self, settings: &NotificationSettings) -> NotifyChannels {
        match self {
            Self::TurnEnded => settings.turn_ended,
            Self::NeedsInput => settings.needs_input,
            Self::TaskDone => settings.task_done,
            Self::TaskFailed => settings.task_failed,
            Self::SessionDied => settings.session_died,
            Self::Decision => settings.decision,
            Self::FlowNotice => settings.flow_notice,
            Self::FlowFailed => settings.flow_failed,
        }
    }

    /// Events that wait on the user stay until their cause clears, and what a flow reports
    /// until it is dismissed; completions are only shown.
    fn persistent(self) -> bool {
        self.is_alert() || self == Self::Decision
    }

    /// The kinds the Inbox lists as alerts. Decision notices point at the Inbox's own items.
    pub(crate) fn is_alert(self) -> bool {
        matches!(
            self,
            Self::NeedsInput
                | Self::TaskFailed
                | Self::SessionDied
                | Self::FlowNotice
                | Self::FlowFailed
        )
    }

    /// The kinds flows report. Each entry says something of its own, so none replaces another,
    /// and nothing but the user ever clears one.
    fn is_from_flow(self) -> bool {
        matches!(self, Self::FlowNotice | Self::FlowFailed)
    }
}

/// Entries kept at most of each kind flows report; the oldest leaves for a new one. A flow can
/// run unattended for weeks, and unlike the other alerts these have no cause that clears.
const MAX_FROM_FLOWS: usize = 100;

/// What a source reports. Policy decides channels and persistence.
#[derive(Debug, Clone)]
pub(crate) struct NotificationDraft {
    pub(crate) kind: NotificationKind,
    pub(crate) session: String,
    pub(crate) title: String,
    pub(crate) body: String,
    pub(crate) task_id: String,
    /// The decision a `Decision` notice announces.
    pub(crate) decision: Option<String>,
    /// What a flow's notice or failure is about, labelled, and the ID of the project it is in.
    pub(crate) about: Vec<Reference>,
    pub(crate) project: String,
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
    /// Absent from lists saved before decisions existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) decision: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) about: Vec<Reference>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) project: String,
}

impl NotificationView {
    /// Whether this newer pending entry replaces `old`.
    fn supersedes(&self, old: &NotificationView) -> bool {
        old.kind == self.kind
            && match self.kind {
                NotificationKind::Decision => old.decision == self.decision,
                kind if kind.is_from_flow() => false,
                // Each failed task is its own alert, resolved by its own task.
                NotificationKind::TaskFailed if !self.task_id.is_empty() => {
                    old.task_id == self.task_id
                }
                _ => old.session == self.session,
            }
    }
}

/// Keeps the newest [`MAX_FROM_FLOWS`] entries of `kind`.
fn drop_oldest(pending: &mut Vec<NotificationView>, kind: NotificationKind) {
    let kept = pending.iter().filter(|view| view.kind == kind).count();
    let mut excess = kept.saturating_sub(MAX_FROM_FLOWS);
    pending.retain(|view| {
        let dropped = excess > 0 && view.kind == kind;
        excess -= usize::from(dropped);
        !dropped
    });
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
    /// Every change to the pending list is an Inbox change.
    inbox: Arc<InboxSignal>,
    state: Mutex<State>,
    /// Pending notifications survive daemon restarts here; None keeps them in memory.
    store: Option<Store>,
}

impl Notifications {
    /// In memory only, for tests.
    #[cfg(test)]
    pub(crate) fn new(events: EventPublisher) -> Self {
        let inbox = Arc::new(InboxSignal::new(events.clone(), Arc::default()));
        Self::build(events, inbox, None)
    }

    /// Load the pending list kept at `path`, and keep it there after each change.
    pub(crate) fn persisted(
        path: PathBuf,
        events: EventPublisher,
        inbox: Arc<InboxSignal>,
    ) -> Self {
        Self::build(events, inbox, Some(path))
    }

    fn build(events: EventPublisher, inbox: Arc<InboxSignal>, path: Option<PathBuf>) -> Self {
        let stored = path.as_deref().map(store::load).unwrap_or_default();
        let state = State {
            next_id: stored.next_id,
            pending: stored.pending,
            os_owner: OsOwner::default(),
        };
        Self(Arc::new(Inner {
            events,
            inbox,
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
            decision: draft.decision,
            about: draft.about,
            project: draft.project,
        };
        let id = view.id;
        if persistent {
            // One pending entry per session and kind, per decision for decisions: the newest
            // replaces the older.
            state.pending.retain(|old| !view.supersedes(old));
            state.pending.push(view.clone());
            if view.kind.is_from_flow() {
                drop_oldest(&mut state.pending, view.kind);
            }
            // Otherwise unbounded: every pending entry is an open Inbox item that leaves when
            // its cause clears (one per session and kind, per failed task or per open
            // decision), so evicting one would silently drop something still unresolved.
            self.publish_pending(&state);
        }
        self.0
            .events
            .emit(Event::Notification { notification: view });
        Some(id)
    }

    /// Remove the given ids, and every alert of `session` when it is given. A decision
    /// notice stays until its decision leaves the Inbox, so neither path dismisses it.
    /// Returns what was removed.
    pub(crate) fn dismiss(&self, ids: &[u64], session: Option<&str>) -> Vec<NotificationView> {
        self.remove(|view| {
            view.kind != NotificationKind::Decision
                && (ids.contains(&view.id) || session == Some(view.session.as_str()))
        })
    }

    /// A stopped session was renamed: its pending entries follow it, so its restart or
    /// removal resolves them, and a new session under the old name inherits none. The Inbox
    /// changes even without an entry: it shows an open question's asker by name.
    pub(crate) fn rename_session(&self, old: &str, new: &str) {
        let mut state = self.state();
        let mut moved = false;
        for view in state.pending.iter_mut().filter(|view| view.session == old) {
            new.clone_into(&mut view.session);
            if view.kind == NotificationKind::Decision
                && let Some(question) = view.title.strip_prefix(&asks(old))
            {
                view.title = asks(new) + question;
            }
            moved = true;
        }
        if moved {
            self.publish_pending(&state);
        } else {
            self.0.inbox.changed();
        }
    }

    /// The decision left the Inbox (answered, withdrawn or expired).
    pub(crate) fn resolve_decision(&self, decision: &str) {
        self.remove(|view| {
            view.kind == NotificationKind::Decision && view.decision.as_deref() == Some(decision)
        });
    }

    /// Remove exactly these entries, found resolved by a caller that read them earlier.
    /// An entry raised since has a new id, so it stays.
    /// Returns how many of them were still pending.
    pub(crate) fn resolve_ids(&self, ids: &[u64]) -> usize {
        if ids.is_empty() {
            return 0;
        }
        self.remove(|view| ids.contains(&view.id)).len()
    }

    /// The session's pending needs-input entry (at most one: a new one supersedes it).
    pub(crate) fn needs_input(&self, session: &str) -> Option<u64> {
        self.state()
            .pending
            .iter()
            .find(|view| view.kind == NotificationKind::NeedsInput && view.session == session)
            .map(|view| view.id)
    }

    /// Pending failed-task alerts as (entry id, task ID), so a caller can skip reading
    /// tasks when there are none and resolve exactly what it checked.
    pub(crate) fn failed_task_alerts(&self) -> Vec<(u64, String)> {
        self.state()
            .pending
            .iter()
            .filter(|view| view.kind == NotificationKind::TaskFailed && !view.task_id.is_empty())
            .map(|view| (view.id, view.task_id.clone()))
            .collect()
    }

    /// Pending decision notices as (entry id, decision ID).
    pub(crate) fn decision_notices(&self) -> Vec<(u64, String)> {
        self.state()
            .pending
            .iter()
            .filter(|view| view.kind == NotificationKind::Decision)
            .filter_map(|view| Some((view.id, view.decision.clone()?)))
            .collect()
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
        self.0.inbox.changed();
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

/// How a decision notice's title starts; a rename replaces it.
pub(super) fn asks(asker: &str) -> String {
    format!("{asker} asks: ")
}

#[cfg(test)]
#[path = "notifications_tests.rs"]
mod tests;
