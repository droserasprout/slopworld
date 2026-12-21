//! Live edit facts, label application and rename handoffs.
//! Application session_edits owns configuration transactions and private-state coordination.
//! Host metadata belongs to host_metadata; lifecycle owns launch/stop and views owns projection.

use super::lifecycle::stop::{finish_reader, take_reader_for_abort};
use super::*;
use anyhow::anyhow;

impl SessionRuntime {
    /// Live rows and names reserved by in-flight worker spawns.
    pub(crate) async fn live_name_exists(&self, name: &str) -> bool {
        self.live.read().await.contains_key(name)
            || self.reserved_worker_names().iter().any(|held| held == name)
    }

    /// Called under the session operation guard after label persistence succeeds.
    pub(crate) async fn apply_label(&self, name: &str, saved: Option<String>) -> Result<()> {
        {
            let mut live = self.live.write().await;
            let Some(live) = live.get_mut(name) else {
                bail!("no such session: {name}");
            };
            live.cfg.label = saved;
        }
        self.announce_sessions().await;
        Ok(())
    }

    /// Refuses unless the session called `name` is still the one with the persistent
    /// `identity` a caller authorized: the live row's, else the saved one's. A name nothing
    /// holds passes (acting on it reaches no one). Callers check inside the session
    /// operation that acts, so a replacement cannot take the name in between.
    pub(crate) async fn ensure_identity(&self, name: &str, identity: &str) -> Result<()> {
        let live = self
            .live
            .read()
            .await
            .get(name)
            .map(|live| live.cfg.state_id.clone());
        let held = match live {
            Some(held) => Some(held),
            None => self
                .config_authority
                .read_config()
                .await
                .session(name)
                .map(|session| session.state_id.clone()),
        };
        match held {
            Some(held) if held != identity => {
                bail!("agent {name} was replaced since it was named; nothing was done")
            }
            _ => Ok(()),
        }
    }

    pub(crate) async fn host_sessions(&self) -> Vec<String> {
        self.live
            .read()
            .await
            .iter()
            .filter(|(_, live)| live.role.is_host())
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// Return a sanitized launch report for an authorized diagnostic request.
    /// The sandbox module owns artifact parsing and process observation.
    /// API and CLI callers use this shared path to apply the same safeguards.
    pub(crate) async fn sandbox_inspect(&self, name: &str) -> Result<serde_json::Value> {
        let session = self
            .session_cfg(name)
            .await
            .ok_or_else(|| anyhow!("no such session: {name}"))?;
        let host = self.is_host(name).await;
        crate::sandbox::inspect_session(&self.tmux, name, &session, host).await
    }

    pub(crate) async fn session_cfg(&self, name: &str) -> Option<SessionCfg> {
        if let Some(s) = self.config_authority.read_config().await.session(name) {
            return Some(s.clone());
        }
        self.live.read().await.get(name).map(|l| l.cfg.clone())
    }

    /// Running unsaved rows that name `project`. A Down row with a reader is a launch
    /// still inside its session operation.
    pub(crate) async fn unsaved_project_users(&self, cfg: &Config, project: &str) -> Vec<String> {
        let live = self.live.read().await;
        let mut users: Vec<String> = live
            .values()
            .filter(|row| row.cfg.project == project)
            .filter(|row| row.state != State::Down || row.capture.reader_token.is_some())
            .filter(|row| {
                cfg.session(&row.cfg.name).is_none()
                    && !cfg.host_terminals.iter().any(|h| h.name == row.cfg.name)
            })
            .map(|row| row.cfg.name.clone())
            .collect();
        users.sort();
        users
    }

    pub(crate) async fn temporary_project_exists(&self, name: &str) -> bool {
        self.temp.read().await.contains_key(name)
    }

    pub(super) async fn project_for(&self, cfg: &Config, s: &SessionCfg) -> Option<ProjectCfg> {
        if let Some(p) = cfg.project_of(s) {
            return self.resolve_worktree(p, &s.worktree).await.ok();
        }
        let temporary_project = self.temp.read().await.get(&s.project).cloned();
        if temporary_project.is_some() {
            return temporary_project;
        }
        // A host tab can remain after deletion of its project entry.
        // Use its last tmux working directory so the ungrouped tab can still restart.
        let path = self
            .live
            .read()
            .await
            .get(&s.name)
            .filter(|l| l.role.is_host())
            .map(|l| l.host_path.clone())
            .filter(|path| !path.trim().is_empty())?;
        Some(ProjectCfg {
            name: s.project.clone(),
            dir: path,
            ..Default::default()
        })
    }

    pub(crate) async fn session_role(&self, name: &str) -> Option<SessionRole> {
        self.live.read().await.get(name).map(|live| live.role)
    }

    pub(crate) async fn is_host(&self, name: &str) -> bool {
        self.live
            .read()
            .await
            .get(name)
            .map(|l| l.role.is_host())
            .unwrap_or(false)
    }

    /// Move a stopped session's live row to its new name. Running agents cannot be
    /// renamed (`session_edits`), so no reader or tmux pane follows the row.
    pub(crate) async fn readopt(self: &Arc<Self>, old: &str, new: &str) {
        let reader = {
            let mut live = self.live.write().await;
            let Some(mut l) = live.remove(old) else {
                return;
            };
            if old != new {
                self.retire_watches(old);
                self.notifications.rename_session(old, new);
            }
            let reader = take_reader_for_abort(&mut l);
            // Input consumers and captures are bound to the old tmux name.
            l.input.sender = None;
            l.capture.emu = None;
            l.capture.reader_token = None;
            l.cfg.name = new.to_string();
            live.insert(new.to_string(), l);
            reader
        };
        finish_reader(reader);
        // The scroll cache is keyed by name.
        self.forget_scroll(old);
        self.forget_scroll(new);
        if let Err(error) = self.activity_cache.rename(old, new) {
            tracing::warn!(
                target: "slopd::activity",
                old = %old,
                new = %new,
                %error,
                "could not rename session activity cache"
            );
        }
    }
}

#[cfg(test)]
#[path = "sessions_tests.rs"]
mod tests;
