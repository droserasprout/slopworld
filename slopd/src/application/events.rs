//! Published daemon events and their shared encoded representation.

use super::projects::ProjectView;
use crate::config::LibraryItemCfg;
use crate::session::{ScreenView, SessionTitle, SessionView};
use std::sync::{Arc, OnceLock};

/// Producers share one channel and one encoded message per publication.
#[derive(Clone)]
pub(crate) struct EventPublisher(tokio::sync::broadcast::Sender<Arc<EventMessage>>);

impl EventPublisher {
    pub(super) fn new(capacity: usize) -> Self {
        Self(tokio::sync::broadcast::channel(capacity).0)
    }

    pub(super) fn subscribe(&self) -> tokio::sync::broadcast::Receiver<Arc<EventMessage>> {
        self.0.subscribe()
    }

    pub(crate) fn emit(&self, event: Event) {
        drop(self.0.send(EventMessage::new(event)));
    }
}

#[derive(Debug, Clone)]
pub enum Event {
    Capabilities {
        capabilities: crate::runtime::Capabilities,
    },
    Sessions {
        sessions: Vec<SessionView>,
    },
    /// Listed titles that moved since the previous push; nothing else in the catalog did.
    SessionTitles {
        titles: Vec<SessionTitle>,
    },
    /// `checkouts` is aligned with `projects`: one entry per project. `revision` orders
    /// catalog builds (`projects::Catalog`).
    Projects {
        projects: Vec<ProjectView>,
        checkouts: Vec<crate::application::worktrees::ProjectCheckouts>,
        revision: u64,
    },
    Library {
        library: Vec<LibraryItemCfg>,
    },
    Screen {
        screen: ScreenView,
    },
    Clipboard {
        name: String,
        run_id: u64,
        text: String,
    },
    Usage {
        usage: crate::usage::Snapshot,
    },
    Audio {
        audio: crate::audio::AudioState,
    },
    Jukebox {
        jukebox: crate::jukebox::Catalog,
    },
    ClientPreferencesChanged {
        revision: u64,
    },
    /// One delivery; root connections only.
    Notification {
        notification: super::notifications::NotificationView,
    },
    /// Every pending persistent notification, sent whole after each change.
    Attention {
        pending: Vec<super::notifications::NotificationView>,
    },
    /// Sent on the socket that asked to watch the paths, never broadcast.
    FilesChanged {
        files: crate::files::watch::Report,
        checkouts: crate::files::watch::Report,
    },
    /// Sent on one socket after it carried nothing else for a while, never broadcast.
    Heartbeat,
    /// A paste or prompt insert that failed; sent only on the socket that sent it, which has no
    /// other way to learn the reason.
    CommandFailed {
        session: String,
        action: &'static str,
        message: String,
    },
    /// Flows of these projects changed (source, settings, validity); root connections only.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "emitted once the flows service lands (SW-690)")
    )]
    FlowsChanged {
        projects: Vec<String>,
    },
    /// These runs changed status, wait or journal; root connections only.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "emitted once the flows service lands (SW-690)")
    )]
    RunsChanged {
        runs: Vec<String>,
    },
    /// Decisions or alerts changed; root connections only.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "emitted once the flows service lands (SW-690)")
    )]
    InboxChanged {
        open_decisions: u32,
    },
}

/// Shared event with lazy wire encoding. Keep the payload available for per-client filtering.
pub(crate) struct EventMessage {
    event: Event,
    encoded: OnceLock<Result<Arc<[u8]>, String>>,
}

impl EventMessage {
    pub(crate) fn new(event: Event) -> Arc<Self> {
        Arc::new(Self {
            event,
            encoded: OnceLock::new(),
        })
    }

    pub(crate) fn event(&self) -> &Event {
        &self.event
    }

    /// The transport supplies the encoder; all subscribers share its accepted bytes or error.
    pub(crate) fn encode_with(
        &self,
        encode: impl FnOnce(&Event) -> Result<Arc<[u8]>, String>,
    ) -> Result<Arc<[u8]>, String> {
        self.encoded.get_or_init(|| encode(&self.event)).clone()
    }
}

#[cfg(test)]
#[path = "events_tests.rs"]
mod tests;
