//! Adapt host lifecycle to music's player service.
use super::{Application, launch::Launches};
use crate::config::LibraryItemKind;
use crate::session::{
    ExecutionSource, HostLifetime, LaunchContent, LaunchDestination, LaunchOptions, LaunchRequest,
    SessionRuntime,
};
use anyhow::Result;
use std::sync::Arc;

pub(crate) struct MusicOperations {
    sessions: Arc<SessionRuntime>,
    launches: Launches,
}

impl MusicOperations {
    pub(crate) fn new(application: &Application) -> Self {
        Self {
            sessions: application.sessions.clone(),
            launches: Launches::new(application),
        }
    }
}

impl crate::music::HostSessions for MusicOperations {
    async fn host_sessions(&self) -> Vec<String> {
        self.sessions.host_sessions().await
    }

    async fn launch(
        &self,
        name: &str,
        command: String,
        cols: Option<u16>,
        rows: Option<u16>,
    ) -> Result<String> {
        self.launches
            .run_launch(LaunchRequest {
                content: LaunchContent {
                    name: name.into(),
                    kind: LibraryItemKind::Shell,
                    command: Some(command),
                    text: String::new(),
                },
                execution: ExecutionSource::Host(HostLifetime::Disposable),
                destination: LaunchDestination::Temporary,
                options: LaunchOptions {
                    cols,
                    rows,
                    ..Default::default()
                },
            })
            .await
    }

    async fn stop(&self, name: &str) -> Result<()> {
        self.sessions.stop(name).await
    }
}

#[cfg(test)]
#[path = "music_operations_tests.rs"]
mod tests;
