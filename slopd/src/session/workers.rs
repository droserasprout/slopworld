//! Worker session identity, guarded registration, and caller facts.
//! Application workers coordinates checkouts, tasks, startup and rollback.
use super::*;
use crate::application::workers;
use anyhow::anyhow;
use std::collections::HashSet;

/// A worker name held between spawn stages; dropping it releases the name.
pub(crate) struct WorkerName {
    name: String,
    reserved: Arc<Mutex<HashSet<String>>>,
}

impl Drop for WorkerName {
    fn drop(&mut self) {
        self.reserved
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&self.name);
    }
}

fn name_taken(cfg: &Config, live: &HashMap<String, Live>, tmux: &[String], name: &str) -> bool {
    live.contains_key(name)
        || cfg.session(name).is_some()
        || cfg.host_terminals.iter().any(|tab| tab.name == name)
        || tmux.iter().any(|listed| listed == name)
}

/// A worker row holding a process, as admission sees it.
pub(crate) struct RunningWorker {
    pub(crate) identity: String,
    pub(crate) task: String,
}

fn worker_running(row: &Live) -> bool {
    row.state != State::Down || row.capture.reader_token.is_some()
}

impl SessionRuntime {
    pub(crate) async fn worker_registration_guard(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.worker_spawn.lock().await
    }

    /// Reserve under the exclusive boundary; the name stays taken until the token drops. A
    /// requested name is exact; without one the worker is named after its caller.
    pub(crate) async fn reserve_worker_name(
        &self,
        project: &str,
        caller: &str,
        requested_name: &str,
    ) -> Result<WorkerName> {
        if requested_name.is_empty() {
            let prefix = if caller == crate::tasks::HOST {
                super::validation::name_slug(project, "project")
            } else {
                // A saved agent may have a name that new sessions are refused.
                super::validation::name_slug(caller, "agent")
            };
            return self
                .reserve_numbered_worker_name(&format!("{prefix}-worker"))
                .await;
        }
        check_name(requested_name)?;
        self.reserve_first_free([requested_name.to_owned()])
            .await?
            .ok_or_else(|| {
                anyhow!("Worker name {requested_name:?} is already in use. Choose another name.")
            })
    }

    /// As [`Self::reserve_worker_name`]: `base`, or the first free `base-2`, `base-3`.
    pub(crate) async fn reserve_numbered_worker_name(&self, base: &str) -> Result<WorkerName> {
        check_name(base)?;
        let names =
            std::iter::once(base.to_owned()).chain((2..=u32::MAX).map(|n| format!("{base}-{n}")));
        self.reserve_first_free(names)
            .await?
            .ok_or_else(|| anyhow!("No free worker name for {base:?}."))
    }

    async fn reserve_first_free(
        &self,
        names: impl IntoIterator<Item = String>,
    ) -> Result<Option<WorkerName>> {
        assert!(
            self.session_write_operation_active(),
            "worker name reservation requires session boundary"
        );
        // Surviving panes without a live row still own their names.
        let tmux = self.tmux.list_running().await?;
        let cfg = self.config().await;
        let live = self.live.read().await;
        let mut reserved = self
            .worker_names
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let free = names.into_iter().find(|name| {
            name != crate::tasks::HOST
                && !name_taken(&cfg, &live, &tmux, name)
                && !reserved.contains(name)
        });
        Ok(free.map(|name| {
            reserved.insert(name.clone());
            WorkerName {
                name,
                reserved: self.worker_names.clone(),
            }
        }))
    }

    /// Recheck the reservation against records that changed while the boundary was released,
    /// then give the worker its name and a fresh private identity.
    pub(crate) async fn claim_worker_identity(
        &self,
        session: &mut SessionCfg,
        name: &WorkerName,
    ) -> Result<()> {
        let tmux = self.tmux.list_running().await?;
        let cfg = self.config().await;
        if name_taken(&cfg, &*self.live.read().await, &tmux, &name.name) {
            bail!("Worker name {:?} became unavailable.", name.name);
        }
        session.name.clone_from(&name.name);
        session.state_id = self.allocate_agent_identity().await?;
        Ok(())
    }

    /// Names held by in-flight worker spawns.
    pub(crate) fn reserved_worker_names(&self) -> Vec<String> {
        self.worker_names
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .cloned()
            .collect()
    }

    /// Workers holding a process (a Down row with a reader is a launch still inside its
    /// session operation). Admission decides which of them occupy a slot.
    pub(crate) async fn running_worker_rows(&self) -> Vec<RunningWorker> {
        self.live
            .read()
            .await
            .values()
            .filter(|row| row.cfg.worker && worker_running(row))
            .map(|row| RunningWorker {
                identity: row.cfg.state_id.clone(),
                task: row.cfg.task_id.clone(),
            })
            .collect()
    }

    /// The saved or live session with this private identity, whatever its current name.
    pub(crate) async fn session_cfg_by_identity(&self, identity: &str) -> Option<SessionCfg> {
        if identity.is_empty() {
            return None;
        }
        if let Some(saved) = self
            .config()
            .await
            .sessions
            .iter()
            .find(|session| session.state_id == identity)
        {
            return Some(saved.clone());
        }
        self.live
            .read()
            .await
            .values()
            .find(|row| row.cfg.state_id == identity)
            .map(|row| row.cfg.clone())
    }

    /// The caller may poll once per second while waiting on a worker. Avoid
    /// projecting the whole session catalog for this one activity timestamp.
    pub(crate) async fn worker_idle_since(&self, identity: &str, task: &str) -> Option<u64> {
        self.live
            .read()
            .await
            .values()
            .find(|row| {
                row.cfg.state_id == identity && row.cfg.task_id == task && row.state == State::Idle
            })
            .map(|row| row.state_since)
    }

    /// Whether the named row holds a process; see [`Self::running_worker_rows`].
    pub(crate) async fn worker_running(&self, name: &str) -> bool {
        self.live.read().await.get(name).is_some_and(worker_running)
    }

    /// Install a temporary worker while application retains the worker spawn guard.
    pub(crate) async fn register_temporary_worker(&self, session: &SessionCfg) {
        let mut live = Live::new(session.clone());
        live.role = SessionRole::Agent(AgentLifetime::Temporary);
        self.live.write().await.insert(session.name.clone(), live);
    }

    /// Mark a registered worker as running without starting a process.
    #[cfg(test)]
    pub(crate) async fn mark_running_for_test(&self, name: &str) {
        if let Some(live) = self.live.write().await.get_mut(name) {
            live.state = State::Idle;
        }
    }

    /// Let a registered worker show a Claude permission prompt, or an empty screen, and
    /// look idle since long ago.
    #[cfg(test)]
    pub(crate) async fn show_dialog_for_test(&self, name: &str, open: bool) {
        let screen = if open {
            " Edit file\r\n src/main.rs\r\n\r\n Do you want to make this edit to main.rs?\r\n \
             \u{276f} 1. Yes\r\n   2. Yes, allow all edits during this session (shift+tab)\r\n   \
             3. No\r\n\r\n Esc to cancel \u{b7} Tab to amend"
        } else {
            ""
        };
        let mut emu = crate::emu::SessionEmu::new(80, 24);
        emu.feed(screen.as_bytes());
        self.apply_frame(name, emu.render()).await;
        if let Some(live) = self.live.write().await.get_mut(name) {
            live.cfg.cmd = Some("claude".into());
            live.state = State::Idle;
            live.state_since = 0;
        }
    }

    /// Update an unsaved worker's access. The tmux snapshot is written only while the
    /// worker holds a process; a stopped or queued worker gets it at its next start, which
    /// writes the snapshot from the live row.
    pub(crate) async fn set_temporary_worker_access(&self, session: &SessionCfg) -> Result<()> {
        if self.worker_running(&session.name).await {
            self.tmux.set_worker_config(&session.name, session).await?;
        }
        if let Some(live) = self.live.write().await.get_mut(&session.name) {
            anyhow::ensure!(
                live.cfg.state_id == session.state_id,
                "Worker identity changed"
            );
            live.cfg.permissions.clone_from(&session.permissions);
        }
        Ok(())
    }
}

impl SessionRuntime {
    /// Capture runtime facts while the caller retains its session operation lease.
    pub(crate) async fn worker_caller(&self, caller: &str) -> workers::Caller {
        if caller == crate::tasks::HOST {
            workers::Caller::Root
        } else if self.is_host(caller).await {
            workers::Caller::HostTerminal
        } else {
            match self.session_cfg(caller).await {
                Some(session) => workers::Caller::Agent {
                    permissions: self.config().await.acting_permissions(&session),
                    project: session.project,
                    identity: session.state_id,
                },
                None => workers::Caller::Missing,
            }
        }
    }
}

#[cfg(test)]
#[path = "workers_tests.rs"]
mod tests;
