//! Feature operation entry points and daemon-wide services constructed at startup.
//! Session runtime supplies identity and operation leases; API owns wire encoding.
//! Feature entry points coordinate operations through runtime leases; live validation,
//! state, registration, lifecycle and reconciliation remain with session.
mod agent_templates;
mod configuration;
mod state;
pub(crate) use configuration::Configuration;
pub(crate) use state::Application;
#[cfg(test)]
pub(crate) use state::{test_application, test_application_with_socket};
pub(crate) mod briefing;
pub(crate) mod browser_sessions;
pub(crate) mod catalogs;
pub(crate) mod checks;
pub(crate) mod client_preferences;
pub(crate) mod file_actions;
pub(crate) mod finish_gate;
pub(crate) mod landing;
pub(crate) mod worker_queue;
pub(crate) mod worker_tasks;
pub(crate) mod workers;
pub(crate) mod worktrees;
pub(crate) use agent_templates::{AgentTemplates, TemplateCatalog, TemplatePersistence};
mod workspace;
mod workspace_identity;
pub(crate) use workspace::Workspace;
pub(crate) use workspace_identity::WorkspaceIdentities;
mod config_authority;
pub(crate) use config_authority::{AuthChange, ConfigAuthority};
pub(crate) mod errands;
mod events;
pub(crate) mod inbox;
pub(crate) mod launch;
mod launch_sessions;
pub(crate) mod library;
mod music;
pub(crate) mod notifications;
pub(crate) mod projects;
pub(crate) mod stored_state;
pub(crate) use library::{LibraryMutation, LibraryRuntime};
pub(crate) mod board_edits;
pub(crate) mod boards;
pub(crate) mod flow_events;
pub(crate) mod flows;
mod maintenance;
pub(crate) mod one_shot;
pub(crate) mod startup;
mod usage;
mod viewers;
use crate::tasks::io::TaskStore;
use anyhow::{Context, Result};
pub(crate) use events::{Event, EventMessage, EventPublisher};
use std::sync::Arc;
use tokio::sync::{RwLock, broadcast};

pub(crate) struct Services {
    tasks: TaskStore,
    pub(crate) boards: boards::Store,
    /// The flow event journal: the board and workspace outboxes and their wake-up.
    pub(crate) flow_events: Arc<flow_events::FlowEvents>,
    /// One-shot workers whose task ended, for the loop that stops them (`one_shot::spawn`).
    pub(crate) one_shot_ends: Arc<one_shot::OneShotEnds>,
    pub(crate) catalogs: Arc<catalogs::CatalogState>,
    pub(crate) templates: AgentTemplates,
    pub(crate) client_preferences: client_preferences::Store,
    pub(crate) browser_sessions: browser_sessions::BrowserSessions,
    pub(crate) radio_listeners: Arc<crate::audio::relay::Listeners>,
    pub(crate) music: crate::music::Music,
    usage: RwLock<crate::usage::Snapshot>,
    root_viewers: tokio::sync::watch::Sender<usize>,
    events: EventPublisher,
    pub(crate) notifications: notifications::Notifications,
    /// Inbox decisions in `flows.sqlite3`; `inbox::Inbox` coordinates their effects.
    pub(crate) decisions: crate::flows::decisions::DecisionStore,
    /// The flow store's state: its write lock, kept check results and reload stamps.
    pub(crate) flows: flows::FlowsRuntime,
    /// The Inbox revision and push (shared with `notifications`), change lock and
    /// departed-asker tracking.
    pub(crate) inbox: inbox::InboxRuntime,
    /// Spawns waiting for a slot under `daemon.workers.max_running`.
    pub(crate) worker_queue: Arc<worker_queue::WorkerQueue>,
    pub(crate) checks: checks::CheckState,
    pub(crate) projects_push: projects::CatalogPush,
    /// The flow engine, registered once its loop starts (`flows::engine::daemon::spawn`).
    pub(crate) flow_engine: std::sync::OnceLock<Arc<crate::flows::engine::daemon::DaemonEngine>>,
}

impl Services {
    pub(crate) async fn load(
        data: &std::path::Path,
        config: &std::path::Path,
        tmux: crate::tmux::Tmux,
    ) -> Result<Arc<Self>> {
        let tasks = TaskStore::load(data.to_owned())
            .await
            .with_context(|| format!("loading task store in {}", data.display()))?;
        let templates = AgentTemplates::load(crate::agent_templates::AgentTemplateStore::path_for(
            &config.join("config.toml"),
        ))
        .await?;
        let mut services = Self::new(data, tasks, tmux, 256, templates);
        services.client_preferences = client_preferences::Store::new(
            config.join("client-preferences.json"),
            services.events.clone(),
        );
        services.catalogs = Arc::new(catalogs::CatalogState::load());
        services.checks = checks::CheckState::load(data.join("checks.json"))
            .await
            .with_context(|| format!("loading check runs in {}", data.display()))?;
        Ok(Arc::new(services))
    }

    pub(crate) fn new(
        data: &std::path::Path,
        tasks: TaskStore,
        tmux: crate::tmux::Tmux,
        event_capacity: usize,
        templates: AgentTemplates,
    ) -> Self {
        let events = EventPublisher::new(event_capacity);
        let appended = Arc::new(tokio::sync::Notify::new());
        let boards = boards::Store::new(data.join("boards.sqlite3")).notifying(appended.clone());
        let flow_events = Arc::new(flow_events::FlowEvents::new(data, &boards, appended));
        tasks.observe(flow_events.workspace.clone());
        let one_shot_ends = Arc::new(one_shot::OneShotEnds::new());
        tasks.observe(one_shot_ends.clone());
        // Decision events go to the workspace outbox, after the decision commits.
        let decisions = crate::flows::decisions::DecisionStore::new(
            data.join(crate::flows::store::FILE_NAME),
            flow_events.sink(),
        );
        let signal = Arc::new(inbox::InboxSignal::new(
            events.clone(),
            decisions.open_counter(),
        ));
        Self {
            tasks,
            boards,
            flow_events,
            one_shot_ends,
            catalogs: Arc::new(catalogs::CatalogState::new(None, None)),
            templates,
            browser_sessions: browser_sessions::BrowserSessions::new(
                data.join("browser-sessions.json"),
            ),
            client_preferences: client_preferences::Store::new(
                data.join("client-preferences.json"),
                events.clone(),
            ),
            notifications: notifications::Notifications::persisted(
                data.join("notifications.json"),
                events.clone(),
                signal.clone(),
            ),
            decisions,
            flows: flows::FlowsRuntime::new(data.join(crate::flows::store::FILE_NAME)),
            inbox: inbox::InboxRuntime::new(signal),
            events,
            radio_listeners: Arc::default(),
            music: crate::music::Music::new(tmux),
            usage: RwLock::new(Default::default()),
            root_viewers: tokio::sync::watch::Sender::new(0),
            worker_queue: Arc::default(),
            #[cfg(not(test))]
            checks: checks::CheckState::new(data.join("checks.json")),
            #[cfg(test)]
            checks: checks::CheckState::plain(data.join("checks.json")),
            projects_push: projects::CatalogPush::default(),
            flow_engine: std::sync::OnceLock::new(),
        }
    }

    /// Startup handoff; the runtime keeps individual capabilities, not this service owner.
    pub(crate) fn session_services(self: &Arc<Self>) -> crate::session::RuntimeServices {
        crate::session::RuntimeServices {
            tasks: self.tasks.clone(),
            events: self.events.clone(),
            notifications: self.notifications.clone(),
            departures: self.inbox.departures.clone(),
            #[cfg(test)]
            application: self.clone(),
        }
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<Arc<EventMessage>> {
        self.events.subscribe()
    }

    pub(crate) fn emit(&self, event: Event) {
        self.events.emit(event);
    }
}

#[cfg(test)]
mod test_support;

mod template_operations;
pub(crate) use template_operations::TemplateOperations;

mod music_operations;
pub(crate) use music_operations::MusicOperations;

mod session_edits;
pub(crate) use session_edits::SessionEdits;

mod config_runtime;
mod host_records;
pub(crate) use host_records::HostRecords;

#[cfg(test)]
mod configuration_record_tests;
#[cfg(test)]
mod project_operations_tests;
#[cfg(test)]
mod session_fixture_tests;
#[cfg(test)]
mod workspace_operations_tests;
