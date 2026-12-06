//! Reconcile one config snapshot: prune, refresh rows, autostart, then adopt surviving panes.

use super::stop::{DetachCause, ReaderDisposition, finish_reader};
use crate::session::*;

/// Own reconciliation order; callers enter through `SessionRuntime::sync_from_config`.
pub(in crate::session) struct ConfigReconciler;

impl ConfigReconciler {
    /// Apply the snapshot before recovering panes that are absent from configuration.
    pub(in crate::session) async fn sync(manager: &Arc<SessionRuntime>) -> Result<()> {
        let cfg = manager.config().await;
        manager.prune_removed(&cfg).await;

        manager.upsert_sessions(&cfg).await;
        manager.upsert_host_terminals(&cfg).await;
        let titles_changed = manager.reconcile_title_settings(&cfg).await;
        manager.autostart(&cfg).await;
        manager.autostart_host_terminals(&cfg).await;

        let adopted = manager.adopt_orphans(&cfg).await?;
        if titles_changed || adopted {
            manager.announce_sessions().await;
        }
        Ok(())
    }
}

impl SessionRuntime {
    /// Detach removed configured rows, preserving temporary sessions and saved host tabs.
    pub(in crate::session) async fn prune_removed(self: &Arc<Self>, cfg: &Config) {
        let names: Vec<String> = {
            let live = self.live.read().await;
            live.iter()
                .filter(|(name, row)| !keep_live_session(cfg, name, row))
                .map(|(name, _)| name.clone())
                .collect()
        };
        let mut ready = Vec::new();
        let mut terminal_guards = Vec::new();
        for name in names {
            terminal_guards.push(self.terminal_boundary(&name).write_owned().await);
            // Replacing a host or a different durable agent identity requires the
            // old process to end before a new agent can be planned or adopted.
            let incompatible = {
                let live = self.live.read().await;
                live.get(&name)
                    .is_some_and(|row| identity_conflict(cfg, &name, row))
            };
            if incompatible && let Err(error) = self.retire_incompatible(&name).await {
                tracing::error!("cannot retire incompatible session {name}: {error:#}");
                continue;
            }
            ready.push(name);
        }
        let mut plans = {
            let mut live = self.live.write().await;
            ready
                .iter()
                .filter_map(|name| {
                    tracing::info!("agent {name} is gone from the config, ending its reader");
                    self.detach_live_locked(&mut live, name, &DetachCause::ConfigRemoval)
                })
                .collect::<Vec<_>>()
        };

        drop(terminal_guards);

        // Abort the whole batch before cleanup yields, so cancellation cannot strand readers.
        for plan in &mut plans {
            finish_reader(std::mem::replace(&mut plan.reader, ReaderDisposition::None));
        }
        for plan in plans {
            // Worker persistence errors remain queued for maintenance.
            drop(self.execute_cleanup(plan).await);
        }
    }

    /// End an incompatible identity's process. A failed listing keeps the row: it is
    /// no evidence that the process exited.
    async fn retire_incompatible(&self, name: &str) -> Result<()> {
        if self.tmux.running_checked(name).await? {
            self.tmux.kill(name).await?;
        }
        Ok(())
    }

    /// Refresh configured agent rows and seed new rows with cached titles.
    pub(in crate::session) async fn upsert_sessions(&self, cfg: &Config) {
        let mut live = self.live.write().await;
        for s in &cfg.sessions {
            let title = TitleCapture::restored(self.title_cache.latest(&s.name));
            if let Some(row) = live.get_mut(&s.name) {
                if identity_conflict(cfg, &s.name, row) {
                    tracing::error!("cannot reuse incompatible live identity for {}", s.name);
                    continue;
                }
                row.cfg = s.clone();
                row.launch = LaunchContext::default();
            } else {
                live.insert(s.name.clone(), Live::new(s.clone(), title));
            }
        }
    }

    /// Restore saved host tabs without overwriting an existing non-host identity.
    pub(in crate::session) async fn upsert_host_terminals(&self, cfg: &Config) {
        let mut live = self.live.write().await;
        for tab in &cfg.host_terminals {
            if let Err(error) = crate::session::check_name(&tab.name) {
                tracing::warn!("ignoring invalid host terminal {}: {error:#}", tab.name);
                continue;
            }
            if cfg.session(&tab.name).is_some() {
                tracing::warn!(
                    "ignoring host terminal {} because an agent has the same name",
                    tab.name
                );
                continue;
            }
            let mut session = SessionCfg {
                name: tab.name.clone(),
                label: tab.label.clone(),
                project: tab.project.clone(),
                command: cfg.defaults.shell.clone(),
                autostart: tab.autostart,
                ..Default::default()
            };
            let path = if tab.path.trim().is_empty() {
                cfg.project(&tab.project)
                    .map(|p| crate::config::expand(&p.dir))
                    .unwrap_or_default()
            } else {
                crate::config::expand(&tab.path)
            };
            if let Some(l) = live.get_mut(&tab.name) {
                if !l.role.is_host() {
                    continue;
                }
                // Catalog edits do not replace the shell or its queued input owner.
                session.state_id.clone_from(&l.cfg.state_id);
                l.cfg = session;
                l.launch = LaunchContext::default();
                l.role = SessionRole::HostShell;
                l.host_path = path;
                continue;
            }

            let mut l = Live::new(session, TitleCapture::default());
            l.role = SessionRole::HostShell;
            l.host_path = path;
            live.insert(tab.name.clone(), l);
        }
    }

    /// Start missing agent panes; workers require an explicit task request.
    pub(in crate::session) async fn autostart(self: &Arc<Self>, cfg: &Config) {
        for s in cfg.sessions.iter().filter(|s| s.autostart && !s.worker) {
            if self.tmux.exists(&s.name).await {
                continue;
            }
            if let Err(e) = self.start(&s.name).await {
                tracing::error!("autostart {}: {e:#}", s.name);
            }
        }
    }

    /// Start missing saved host panes whose catalog entries enable autostart.
    pub(in crate::session) async fn autostart_host_terminals(self: &Arc<Self>, cfg: &Config) {
        for tab in cfg
            .host_terminals
            .iter()
            .filter(|tab| tab.autostart && cfg.session(&tab.name).is_none())
        {
            if self.tmux.exists(&tab.name).await {
                continue;
            }
            if let Err(error) = self.start(&tab.name).await {
                tracing::error!("autostart host terminal {}: {error:#}", tab.name);
            }
        }
    }
}

/// Configured agents and temporary rows survive; saved host tabs must remain in the catalog.
fn keep_live_session(cfg: &Config, name: &str, live: &Live) -> bool {
    if cfg.session(name).is_some() {
        return !identity_conflict(cfg, name, live);
    }
    match live.role {
        SessionRole::Agent(AgentLifetime::Durable) => false,
        SessionRole::Agent(AgentLifetime::Temporary) | SessionRole::HostAction => true,
        SessionRole::HostShell => cfg.host_terminals.iter().any(|tab| tab.name == name),
    }
}

fn identity_conflict(cfg: &Config, name: &str, live: &Live) -> bool {
    cfg.session(name)
        .is_some_and(|session| live.role.is_host() || live.cfg.state_id != session.state_id)
}

#[cfg(test)]
#[path = "reconcile_tests.rs"]
mod tests;

impl SessionRuntime {
    /// Hold the session boundary across the complete reconciliation pass.
    pub async fn sync_from_config(self: &Arc<Self>) {
        if let Err(error) = self.sync_from_config_checked().await {
            tracing::warn!("session reconciliation failed: {error:#}");
        }
    }

    /// Startup must not infer worker loss after incomplete pane discovery.
    pub(crate) async fn sync_from_config_checked(self: &Arc<Self>) -> Result<()> {
        self.session_operation(ConfigReconciler::sync(self)).await
    }
}
