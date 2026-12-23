//! Live identity/reference capture for workspace reservation. The session boundary reserves the selected ID
//! through task/config publication; private-state discovery runs without state locks.
//! Also answers which agents own private state and app profiles: saved agents plus the
//! temporary workers and errands that exist only in the live map.

use super::*;
use std::collections::HashSet;

impl SessionRuntime {
    /// Stable identity and spawn task of each live one-shot worker. The session
    /// retains both even after the sender removes the task.
    pub(crate) async fn one_shot_workers(&self) -> Vec<(String, String)> {
        self.live
            .read()
            .await
            .values()
            .filter(|live| {
                live.role.is_temporary_agent() && live.cfg.worker && !live.cfg.task_id.is_empty()
            })
            .map(|live| (live.cfg.state_id.clone(), live.cfg.task_id.clone()))
            .collect()
    }

    /// Called only while creating a session under the exclusive session boundary.
    /// Ordinary edits retain identity and never inventory private state or tasks.
    pub(crate) async fn allocate_agent_identity(&self) -> Result<String> {
        assert!(
            self.session_write_operation_active(),
            "agent identity allocation requires session boundary"
        );
        let mut occupied: HashSet<String> = self
            .config_authority
            .read_config()
            .await
            .sessions
            .iter()
            .map(|session| session.state_id.clone())
            .collect();
        occupied.extend(
            self.live
                .read()
                .await
                .values()
                .map(|live| live.cfg.state_id.clone()),
        );
        occupied.extend(self.task_store().participant_identities_async().await?);
        occupied.extend(
            tokio::task::spawn_blocking(crate::sandbox::retained_state_identities)
                .await
                .context("private-state identity inventory failed")??,
        );
        self.identities.allocate_agent_identity(occupied)
    }

    /// Every agent that owns private state or mounts an app profile: the saved agents, then
    /// the live ones config does not hold (temporary workers and errands). Callers that
    /// delete what these own take it under the session boundary, which agent start holds.
    pub(crate) async fn agent_owners(&self) -> Vec<SessionCfg> {
        let mut owners = self.config().await.sessions.clone();
        let saved: HashSet<String> = owners.iter().map(|s| s.name.clone()).collect();
        owners.extend(
            self.live
                .read()
                .await
                .values()
                .filter(|live| !live.role.is_host() && !saved.contains(&live.cfg.name))
                .map(|live| live.cfg.clone()),
        );
        owners
    }
}

#[cfg(test)]
#[path = "identity_tests.rs"]
mod tests;

impl SessionRuntime {
    /// Caller holds the worktree mutation guard inside a session boundary. Cache
    /// directories outlive projects and reserve their identities as well.
    pub(crate) async fn allocate_project_identity(&self) -> Result<String> {
        self.identities
            .allocate_project_identity(&*self.config().await, &self.worktree_records())
    }

    /// Worktree IDs remain reserved by configured/live references after a damaged
    /// catalog; a new checkout must never inherit those attachments.
    pub(crate) async fn allocate_worktree_identity(&self) -> Result<String> {
        let mut occupied: HashSet<String> = self
            .worktree_records()
            .worktrees
            .into_iter()
            .map(|w| w.id)
            .collect();
        occupied.extend(
            self.config()
                .await
                .sessions
                .iter()
                .map(|s| s.worktree.clone()),
        );
        occupied.extend(
            self.live
                .read()
                .await
                .values()
                .map(|live| live.cfg.worktree.clone()),
        );
        self.identities.allocate_worktree_identity(occupied)
    }
}
