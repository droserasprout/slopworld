//! Preserve pane exit evidence and recover a disconnected reader of a live process.
//! Lifecycle owns teardown; tmux owns process status, and sandbox state owns storage.

use super::super::lifecycle::stop::reader_owned_by;
use super::*;
use std::future::Future;
use std::pin::Pin;
use tokio::time::Instant;

pub(super) const CAPTURE_RETRY_DELAY: Duration = Duration::from_secs(2);

/// What the shared stage of reader-end handling left for the exclusive one.
enum ReaderEnd {
    Handled,
    Exited(String),
}

fn retry_due(live: &Live, now: Instant) -> bool {
    live.capture.emu.is_none()
        && live.capture.reader_token.is_none()
        && live.capture.retry_at.is_some_and(|due| due <= now)
}

impl SessionRuntime {
    /// Maintenance owns retry scheduling. Claims and reattachment share the session
    /// boundary, which still keeps stop, restart and forget from reviving a retired run;
    /// only a confirmed exit takes it exclusively.
    pub(in crate::session) async fn retry_capture_if_due(self: &Arc<Self>) {
        if !self
            .live
            .read()
            .await
            .values()
            .any(|live| retry_due(live, Instant::now()))
        {
            return;
        }
        let manager = self.clone();
        // Owned, so a claimed token is always handed to its reader-end handling.
        self.owned_staged_operation(async move {
            // Recheck under the boundary, then claim due retries under one live lock.
            // Fresh tokens exclude old reader completions.
            let retries = manager
                .session_read_operation(async {
                    let mut live = manager.live.write().await;
                    let now = Instant::now();
                    live.iter_mut()
                        .filter(|(_, current)| retry_due(current, now))
                        .map(|(name, current)| {
                            let token = Arc::new(());
                            current.capture.reader_token = Some(token.clone());
                            current.capture.retry_at = None;
                            (name.clone(), token)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            for (name, token) in retries {
                manager.reader_ended(name, token).await;
            }
        })
        .await;
    }

    // Boxing breaks the reader -> recovery -> reader asynchronous type cycle.
    pub(super) fn reader_ended(
        self: &Arc<Self>,
        name: String,
        token: Arc<()>,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            // Most disconnects leave the pane running. Inspection and reattachment
            // (up to the tmux attach timeout) must not stall every other request.
            let ended = self
                .session_read_operation(Box::pin(self.inspect_reader_end(&name, &token)))
                .await;
            if let ReaderEnd::Exited(reason) = ended {
                self.session_operation(self.retire_exited_reader(&name, &token, reason))
                    .await;
            }
        })
    }

    /// The caller holds the session boundary, at least shared, through inspection and
    /// reader handoff. A confirmed exit is left to the exclusive stage.
    async fn inspect_reader_end(self: &Arc<Self>, name: &str, token: &Arc<()>) -> ReaderEnd {
        if !self
            .live
            .read()
            .await
            .get(name)
            .is_some_and(|l| reader_owned_by(l, token))
        {
            return ReaderEnd::Handled;
        }
        let outcome = match self.confirm_pane_exit(name).await {
            Ok(outcome) => outcome,
            Err(error) => {
                tracing::warn!(session = %name, "control reader disconnected; pane status unavailable, process retained: {error}");
                self.release_completed_reader(name, token).await;
                return ReaderEnd::Handled;
            }
        };
        match outcome {
            Some(reason) => ReaderEnd::Exited(reason),
            None => {
                self.recover_capture(name, token).await;
                ReaderEnd::Handled
            }
        }
    }

    /// The caller holds the session boundary exclusively. A stop or restart that ran
    /// between the stages retired this reader's token, and then nothing is left to do.
    async fn retire_exited_reader(self: &Arc<Self>, name: &str, token: &Arc<()>, reason: String) {
        let (session, host, shell, durable) = {
            let live = self.live.read().await;
            let Some(current) = live.get(name).filter(|l| reader_owned_by(l, token)) else {
                return;
            };
            (
                current.cfg.clone(),
                current.role.is_host(),
                current.role == SessionRole::HostShell,
                current.role.is_durable_agent(),
            )
        };
        // A shell the user closed (`exit`, Ctrl-D) is not restored. One killed by a
        // signal, or whose pane vanished with the tmux server, comes back at start.
        let closed = shell && crate::tmux::Tmux::exited_by_itself(&reason);
        let screen = self.exit_screen(name).await;
        // Host terminals have no private storage owner. Keep their exit reason in
        // the journal instead of creating an orphaned sandbox directory.
        let saved = if host {
            tracing::info!(session = %name, %reason, "host pane exited");
            true
        } else {
            self.save_pane_exit(name, &session, &reason, screen.as_deref())
                .await
        };
        // Register detailed task evidence before retiring the reader or temporary
        // state. Failed task writes stay owned by runtime maintenance after cleanup.
        self.record_worker_failure(
            &session,
            WorkerFailureCause::ProcessExited {
                reason: Some(reason.clone()),
            },
        )
        .await;
        // Keep the dead pane if recording failed; it still holds evidence.
        let terminal = self.terminal_boundary(name).write_owned().await;
        if saved && let Err(error) = self.tmux.kill(name).await {
            tracing::debug!(session = %name, "exit pane cleanup: {error}");
        }
        drop(terminal);
        self.mark_down(name, token).await;
        // A stop request retires the reader first, so only unrequested exits reach here.
        // Errands and one-shot workers end by design; their task reports the outcome.
        // An agent the user quit (Ctrl+D, Ctrl+C) exits with status 0: not worth a notice.
        if durable && !crate::tmux::Tmux::exited_cleanly(&reason) {
            self.notify_session_died(name, session.label.as_deref(), &reason, screen.as_deref())
                .await;
        }
        if closed {
            self.forget_closed_shell(name).await;
        }
    }

    async fn forget_closed_shell(self: &Arc<Self>, name: &str) {
        match self.host_records.forget(self, name).await {
            Ok(_) => {
                self.forget(name).await;
                self.announce_sessions().await;
            }
            // The row stays down; the saved tab returns at the next start.
            Err(error) => {
                tracing::warn!(session = %name, "could not forget closed host shell: {error:#}")
            }
        }
    }

    async fn confirm_pane_exit(&self, name: &str) -> Result<Option<String>> {
        match self.tmux.pane_exit(name).await {
            Ok(outcome) => Ok(outcome),
            Err(error) => {
                // A query failure is not evidence of process exit. Verify absence
                // against a successful server listing before failing its task.
                let names = self.tmux.list_checked().await?;
                if names.iter().any(|current| current == name) {
                    return Err(error);
                }
                Ok(Some("pane disappeared; exit status unknown".into()))
            }
        }
    }

    async fn recover_capture(self: &Arc<Self>, name: &str, token: &Arc<()>) {
        if !self.release_completed_reader(name, token).await {
            return;
        }
        tracing::warn!(session = %name, "control reader disconnected; reattaching to live pane");
        // Attachment takes the terminal writer before sampling dimensions, so a
        // resize admitted after retirement completes before the new mirror is built.
        match self.spawn_reader(name).await {
            // Output since the seeding capture is lost; ask full-screen apps to repaint.
            Ok(true) => {
                let manager = self.clone();
                let name = name.to_owned();
                tokio::spawn(async move { manager.nudge_redraw(&name).await });
            }
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(session = %name, "control reader recovery failed; process retained: {error}");
            }
        }
    }

    /// The dead pane's last 200 lines, else the last screen the reader mirrored.
    async fn exit_screen(&self, name: &str) -> Option<Vec<String>> {
        if let Ok(screen) = self.tmux.capture(name, 200).await {
            return Some(screen.lines);
        }
        let live = self.live.read().await;
        live.get(name)
            .and_then(|live| live.screen.as_ref())
            .map(|screen| screen.lines.iter().map(|line| line.to_string()).collect())
    }

    async fn save_pane_exit(
        &self,
        name: &str,
        session: &SessionCfg,
        reason: &str,
        screen: Option<&[String]>,
    ) -> bool {
        let run_id = self.live.read().await.get(name).map(|live| live.run_id);
        let record = serde_json::json!({
            "session": name,
            "task_id": session.task_id,
            "time_ms": crate::clock::unix_ms(),
            "reason": reason,
            "state_id": session.state_id,
            "run_id": run_id,
            "screen": screen,
        });
        let result = async {
            let dir = crate::sandbox::state_dir(session)?;
            // Diagnostic, and the caller holds the session boundary: do not wait for a sync.
            crate::paths::write_unsynced(dir.join("exit.json"), record.to_string()).await
        }
        .await;
        match result {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!(session = %name, "saving pane exit evidence: {error:#}");
                false
            }
        }
    }
}

#[cfg(test)]
#[path = "exit_tests.rs"]
mod tests;
