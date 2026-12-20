//! Daemon catalog polling and combined application/session maintenance scheduling.
use super::catalogs::Catalog;
use super::{Configuration, Event, Services};
use crate::{clock::unix_ms, session::SessionRuntime};
use std::{sync::Arc, time::Duration};

impl Services {
    pub(crate) fn spawn_maintenance(
        self: &Arc<Self>,
        sessions: Arc<SessionRuntime>,
        app: super::Application,
    ) -> tokio::task::JoinHandle<()> {
        let services = self.clone();
        let configuration = Configuration::new(&app);
        tokio::spawn(async move {
            loop {
                // Register before computing the delay, or a `notify_waiters` wake is lost.
                let wake = sessions.maintenance_wake();
                let notified = wake.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                let delay = services.maintenance_delay(&sessions).await;
                tokio::select! {
                    () = tokio::time::sleep(delay) => services.maintain(&sessions, &configuration, &app).await,
                    () = notified => {}
                }
            }
        })
    }

    async fn reload_if_due(&self, sessions: &Arc<SessionRuntime>, configuration: &Configuration) {
        let now = unix_ms();
        if self.catalogs.claim(Catalog::Config, now) {
            // An unconditional reload would queue for the exclusive boundary, and the fair
            // lock would hold every later reader behind whichever one is slow.
            configuration.reload_if_stale().await;
        }
        if self.catalogs.claim(Catalog::Presets, now) {
            self.reload_presets_if_changed(sessions).await;
        }
        if self.catalogs.claim(Catalog::Jukebox, now)
            && let Err(error) = self.reload_jukebox_if_changed(sessions, false).await
        {
            tracing::warn!("jukebox definitions are not reloadable: {error:#}");
        }
    }

    pub(crate) async fn reload_presets_if_changed(&self, sessions: &Arc<SessionRuntime>) -> bool {
        // The stamp mutex is held across blocking disk work; keep it off runtime workers.
        let catalogs = self.catalogs.clone();
        let reloaded = tokio::task::spawn_blocking(move || catalogs.reload_presets_if_changed())
            .await
            .unwrap_or_else(|error| {
                tracing::warn!("preset reload worker failed: {error}");
                false
            });
        if !reloaded {
            return false;
        }
        tracing::info!("presets changed on disk, reloading");
        sessions.announce_sessions().await;
        sessions.maintenance_wake().notify_waiters();
        true
    }

    pub(crate) async fn reload_jukebox_if_changed(
        &self,
        sessions: &Arc<SessionRuntime>,
        retry_failed: bool,
    ) -> anyhow::Result<bool> {
        let catalogs = self.catalogs.clone();
        let reloaded =
            tokio::task::spawn_blocking(move || catalogs.reload_jukebox_if_changed(retry_failed))
                .await
                .map_err(|error| anyhow::anyhow!("jukebox reload worker failed: {error}"))??;
        if !reloaded {
            return Ok(false);
        }
        tracing::info!("jukebox definitions changed on disk, reloading");
        self.emit(Event::Jukebox {
            jukebox: crate::jukebox::catalog(),
        });
        sessions.maintenance_wake().notify_waiters();
        Ok(true)
    }

    pub(crate) async fn maintenance_delay(&self, sessions: &SessionRuntime) -> Duration {
        let now = unix_ms();
        Duration::from_millis(self.catalogs.deadline(now).saturating_sub(now))
            .min(sessions.maintenance_delay().await)
            .min(Duration::from_millis(1000 - now % 1000))
    }
    async fn maintain(
        &self,
        sessions: &Arc<SessionRuntime>,
        configuration: &Configuration,
        app: &super::Application,
    ) {
        self.reload_if_due(sessions, configuration).await;
        sessions.retick().await;
        // Its own task: starting a worker can take longer than a tick.
        if !self.worker_queue.is_empty() {
            let workers = super::workers::Workers::new(app);
            tokio::spawn(async move { workers.dispatch_queued().await });
        }
        self.flow_events.maintain();
        let inbox = super::inbox::Inbox::new(app);
        // Idle ticks read one atomic: the store keeps its earliest deadline.
        if let Err(error) = inbox.expire_due(unix_ms()).await {
            tracing::warn!("decision deadlines: {error}");
        }
        inbox.resolve_task_alerts().await;
        match self.timers.tick(sessions, app).await {
            Ok(true) => self.announce_library(&*configuration.config().await).await,
            Ok(false) => {}
            Err(error) => tracing::warn!("timer maintenance failed: {error:#}"),
        }
    }
}

#[cfg(test)]
#[path = "maintenance_tests.rs"]
mod tests;
