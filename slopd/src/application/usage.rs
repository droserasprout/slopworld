//! Usage scheduling and retained readout publication; usage owns provider policy.
//! Providers are polled only while a root client (the only usage reader) is connected.
use super::{Event, Services};
use crate::config::DaemonSettings;
use std::sync::Arc;

/// Held by a connected root client for its lifetime; the usage loop idles when none are held.
pub(crate) struct UsageViewer(tokio::sync::watch::Sender<usize>);

impl Drop for UsageViewer {
    fn drop(&mut self) {
        self.0.send_modify(|viewers| *viewers -= 1);
    }
}

impl Services {
    pub(crate) fn usage_viewer(&self) -> UsageViewer {
        self.usage_viewers.send_modify(|viewers| *viewers += 1);
        UsageViewer(self.usage_viewers.clone())
    }

    #[cfg(test)]
    pub(crate) fn usage_viewer_count(&self) -> usize {
        *self.usage_viewers.borrow()
    }

    /// The reader shares accepted configuration, without retaining the session manager.
    pub(crate) fn spawn_usage_poll(
        self: &Arc<Self>,
        settings: DaemonSettings,
    ) -> tokio::task::JoinHandle<()> {
        let services = self.clone();
        tokio::spawn(async move {
            let mut viewers = services.usage_viewers.subscribe();
            let mut pollers = crate::usage::UsagePollers::new();
            loop {
                // Provider due times survive idling, so a first connect polls only what came due.
                if viewers.wait_for(|viewers| *viewers > 0).await.is_err() {
                    return;
                }
                let config = settings.snapshot().await;
                let (snapshot, wait) = pollers.poll_once(&config).await;
                services.set_usage(snapshot).await;
                tokio::select! {
                    () = tokio::time::sleep(wait) => {}
                    _ = viewers.wait_for(|viewers| *viewers == 0) => {}
                }
            }
        })
    }

    pub(crate) async fn usage(&self) -> crate::usage::Snapshot {
        self.usage.read().await.clone()
    }

    pub(crate) async fn set_usage(&self, snap: crate::usage::Snapshot) {
        {
            let mut cur = self.usage.write().await;
            // Clients age rows from each provider's fetch time, so a newer poll is published even
            // when its figures are unchanged.
            if cur.same_readout(&snap) && cur.source_fetched_ms == snap.source_fetched_ms {
                *cur = snap;
                return;
            }
            *cur = snap.clone();
        }
        self.emit(Event::Usage { usage: snap });
    }
}

#[cfg(test)]
#[path = "usage_tests.rs"]
mod tests;
