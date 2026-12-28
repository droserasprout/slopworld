//! Observed host paths and processes, stale-run rejection, and serialized tmux polling.
//! Application HostRecords owns saved records; lifecycle owns launch/adoption.

use super::*;
use crate::clock::PollTimer;
use std::collections::HashMap;
use std::future::Future;

fn update_host_process(l: &mut Live, command: &str) -> bool {
    let process_running = !crate::sandbox::is_shell_command(command);
    if l.process_running == process_running {
        return false;
    }
    l.process_running = process_running;
    true
}

const HOST_METADATA_POLL: Duration = Duration::from_secs(2);

/// Minimum time between two polled path saves of one host shell. The saved path is only a
/// restore hint: live state and tmux follow every `cd` at once, while the durable record
/// (a full configuration commit under the session boundary) trails by at most this long.
pub(super) const HOST_PATH_SAVE_INTERVAL: Duration = Duration::from_secs(60);

/// Poll timing and the outstanding tmux metadata job.
pub(crate) struct HostMetadataPoll {
    // Limits polling across maintenance callers.
    pub(super) timer: PollTimer,
    // A slow listing must not overlap another or block activity classification.
    task: tokio::sync::Mutex<Option<JoinHandle<()>>>,
    // When each host shell's path was last saved. Never held across an await.
    pub(super) saved: std::sync::Mutex<HashMap<String, std::time::Instant>>,
}

impl Default for HostMetadataPoll {
    fn default() -> Self {
        Self {
            timer: PollTimer::new(HOST_METADATA_POLL),
            task: tokio::sync::Mutex::default(),
            saved: std::sync::Mutex::default(),
        }
    }
}

impl HostMetadataPoll {
    /// Whether a polled path for `name` may be saved now.
    fn save_due(&self, name: &str) -> bool {
        self.saved
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(name)
            .is_none_or(|saved| saved.elapsed() >= HOST_PATH_SAVE_INTERVAL)
    }

    fn mark_saved(&self, name: &str) {
        let mut saved = self.saved.lock().unwrap_or_else(|error| error.into_inner());
        // Entries past the interval no longer defer anything; drop those of gone shells.
        saved.retain(|_, at| at.elapsed() < HOST_PATH_SAVE_INTERVAL);
        saved.insert(name.to_string(), std::time::Instant::now());
    }
}

impl SessionRuntime {
    pub(super) async fn remember_host_path(self: &Arc<Self>, name: &str, path: &str) -> bool {
        self.remember_host_path_inner(name, None, path, true).await
    }

    async fn remember_host_path_for_run(
        self: &Arc<Self>,
        name: &str,
        run_id: u64,
        path: &str,
    ) -> bool {
        self.remember_host_path_inner(name, Some(run_id), path, false)
            .await
    }

    async fn remember_host_path_inner(
        self: &Arc<Self>,
        name: &str,
        run_id: Option<u64>,
        path: &str,
        sync_tmux: bool,
    ) -> bool {
        if path.trim().is_empty() {
            return false;
        }
        if let Some(run) = run_id {
            let live = self.live.read().await;
            if !live
                .get(name)
                .is_some_and(|l| l.role.is_host() && l.state != State::Down && l.run_id == run)
            {
                return false;
            }
        }
        let live_changed = {
            let mut live = self.live.write().await;
            live.get_mut(name)
                .filter(|l| {
                    l.role.is_host()
                        && l.host_path != path
                        && run_id.is_none_or(|run| l.run_id == run)
                })
                .map(|l| {
                    l.host_path = path.to_string();
                    true
                })
                .unwrap_or(false)
        };

        // Polls defer the save while a recent one is in the window; a later poll saves the
        // path the shell has settled on. Launch and adoption save at once.
        if run_id.is_some() && !self.host_metadata.save_due(name) {
            return live_changed;
        }
        let (project, cfg_changed) = match self.host_records.remember_path(self, name, path).await {
            Ok(saved) => (saved.project, saved.changed),
            Err(error) => {
                tracing::warn!("could not persist host path for {name}: {error:#}");
                (None, false)
            }
        };
        if cfg_changed {
            self.host_metadata.mark_saved(name);
        }

        if sync_tmux
            && (live_changed || cfg_changed)
            && let Some(project) = project
            && let Err(error) = self.tmux.set_host_metadata(name, &project, path).await
        {
            tracing::debug!("could not refresh host metadata for {name}: {error:#}");
        }
        live_changed || cfg_changed
    }

    async fn host_metadata_targets(&self) -> Vec<(String, u64)> {
        self.live
            .read()
            .await
            .values()
            .filter(|l| l.role.is_host() && l.state != State::Down)
            .map(|l| (l.cfg.name.clone(), l.run_id))
            .collect()
    }

    /// Apply one poll. Most polls change nothing, so each target is first checked against
    /// live and saved state without the session boundary. A target that did change is
    /// applied under the exclusive boundary on its own: readers interleave between targets,
    /// and no reader waits behind a poll that only confirmed what was known.
    async fn apply_host_metadata(
        self: &Arc<Self>,
        targets: Vec<(String, u64)>,
        metadata: std::collections::HashMap<String, crate::tmux::HostMetadata>,
    ) {
        let mut changed = false;
        for (name, run_id) in targets {
            let Some(metadata) = metadata.get(&name) else {
                continue;
            };
            if !self.host_metadata_differs(&name, run_id, metadata).await {
                continue;
            }
            changed |= self
                .session_operation(self.apply_target_metadata(&name, run_id, metadata))
                .await;
        }
        if changed {
            self.announce_sessions().await;
        }
    }

    /// Whether applying `metadata` could change live or saved state. Stale runs and
    /// non-host sessions report no difference; the apply would reject them anyway.
    async fn host_metadata_differs(
        &self,
        name: &str,
        run_id: u64,
        metadata: &crate::tmux::HostMetadata,
    ) -> bool {
        let path = metadata
            .path
            .as_deref()
            .filter(|path| !path.trim().is_empty());
        {
            let live = self.live.read().await;
            let Some(l) = live
                .get(name)
                .filter(|l| l.role.is_host() && l.state != State::Down && l.run_id == run_id)
            else {
                return false;
            };
            if path.is_some_and(|path| l.host_path != path)
                || metadata.command.as_deref().is_some_and(|command| {
                    l.process_running != !crate::sandbox::is_shell_command(command)
                })
            {
                return true;
            }
        }
        // A failed or deferred save leaves live state ahead of the record; save it once due.
        match path {
            Some(path) => {
                self.host_metadata.save_due(name)
                    && !self.host_records.saved_path_matches(name, path).await
            }
            None => false,
        }
    }

    async fn apply_target_metadata(
        self: &Arc<Self>,
        name: &str,
        run_id: u64,
        metadata: &crate::tmux::HostMetadata,
    ) -> bool {
        let mut changed = false;
        if let Some(path) = metadata.path.as_deref() {
            changed |= self.remember_host_path_for_run(name, run_id, path).await;
        }
        if let Some(command) = metadata.command.as_deref() {
            let mut live = self.live.write().await;
            if let Some(l) = live
                .get_mut(name)
                .filter(|l| l.role.is_host() && l.state != State::Down && l.run_id == run_id)
            {
                changed |= update_host_process(l, command);
            }
        }
        changed
    }

    pub(super) async fn start_host_metadata_poll(self: &Arc<Self>) {
        let tmux = self.tmux.clone();
        self.start_host_metadata_poll_with(move || async move {
            tmux.current_host_metadata_all().await
        })
        .await;
    }

    // Acquire inspection work only after admitting the poll. A slow inspection must
    // neither overlap another poll nor hold the session boundary while doing I/O.
    async fn start_host_metadata_poll_with<F>(self: &Arc<Self>, inspect: impl FnOnce() -> F)
    where
        F: Future<Output = Result<HashMap<String, crate::tmux::HostMetadata>>> + Send + 'static,
    {
        let mut poll = self.host_metadata.task.lock().await;
        if let Some(task) = poll.as_ref()
            && !task.is_finished()
        {
            return;
        }
        if let Some(task) = poll.take() {
            drop(task.await);
        }

        let targets = self.host_metadata_targets().await;
        if targets.is_empty() {
            return;
        }

        let manager = self.clone();
        let inspection = inspect();
        *poll = Some(tokio::spawn(async move {
            let started = std::time::Instant::now();
            match inspection.await {
                Ok(metadata) => manager.apply_host_metadata(targets, metadata).await,
                Err(error) => {
                    tracing::debug!(error = %error, "Host metadata poll failed. Retaining known state.");
                }
            }
            tracing::debug!(
                target: "slopd::perf",
                lane = "host-metadata",
                elapsed_us = crate::clock::duration_us(started.elapsed()),
                "host metadata poll"
            );
        }));
    }
}

#[cfg(test)]
#[path = "host_metadata_tests.rs"]
pub(super) mod tests;
