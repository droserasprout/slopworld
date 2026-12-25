//! Session identity validation and operation guards for application credentials.

use super::*;
use crate::config::ProjectScope;

impl SessionRuntime {
    pub async fn cap_ok(&self, cap: &crate::credentials::Cap, session: &str) -> bool {
        // Callers serialize this check and its session operation with lifecycle changes.
        let is_host = self.is_host(session).await;
        cap.allows(session, is_host)
    }

    pub(crate) async fn terminal_cap_ok(
        &self,
        cap: &crate::credentials::Cap,
        session: &str,
    ) -> bool {
        self.cap_ok(cap, session).await
            || self
                .worker_access(cap, session)
                .await
                .is_some_and(|access| access.terminal)
    }

    pub(crate) async fn worker_lifecycle_ok(
        &self,
        cap: &crate::credentials::Cap,
        session: &str,
    ) -> bool {
        self.cap_ok(cap, session).await
            || self
                .worker_access(cap, session)
                .await
                .is_some_and(|access| access.lifecycle)
    }

    /// Resolve current action scopes under the request boundary. Parent identity is
    /// captured, but permissions are never cached on a relationship or credential.
    pub(crate) async fn worker_access(
        &self,
        cap: &crate::credentials::Cap,
        name: &str,
    ) -> Option<crate::config::WorkerAccess> {
        if !cap.is_valid() || self.is_host(name).await {
            return None;
        }
        let target = self.session_cfg(name).await?;
        let principal = cap.principal()?;
        let caller = self.session_cfg(principal).await?;
        let own =
            target.worker && !target.parent_id.is_empty() && target.parent_id == caller.state_id;
        let project = !caller.project.is_empty() && caller.project == target.project;
        let p = caller.permissions;
        let access = crate::config::WorkerAccess {
            followup: p.followup.allows(own, project),
            cancel: p.cancel.allows(own, project),
            terminal: p.terminal.allows(own, project),
            lifecycle: p.lifecycle.allows(own, project),
        };
        (own || access.followup
            || access.cancel
            || access.terminal
            || access.lifecycle
            || p.delete.allows(own, project))
        .then_some(access)
    }

    pub(crate) async fn delete_agent_ok(&self, cap: &crate::credentials::Cap, name: &str) -> bool {
        if cap.may_create() {
            return true;
        }
        if !cap.is_valid() || self.is_host(name).await {
            return false;
        }
        let Some(principal) = cap.principal() else {
            return false;
        };
        let Some(caller) = self.session_cfg(principal).await else {
            return false;
        };
        let Some(target) = self.session_cfg(name).await else {
            return false;
        };
        // No scope reaches the caller itself.
        principal != name
            && caller.permissions.delete.allows(
                target.worker
                    && !target.parent_id.is_empty()
                    && target.parent_id == caller.state_id,
                !caller.project.is_empty() && caller.project == target.project,
            )
    }

    /// Whose worktrees the caller may manage.
    pub(crate) async fn worktree_scope(&self, cap: &crate::credentials::Cap) -> ProjectScope {
        self.scope(cap, |permissions| permissions.worktrees).await
    }

    /// Whose worktrees the caller may land, which moves the base branch.
    pub(crate) async fn land_scope(&self, cap: &crate::credentials::Cap) -> ProjectScope {
        self.scope(cap, crate::config::AgentPermissions::landing)
            .await
    }

    /// Everything for root; for a live grant, what its own session's permissions say now.
    async fn scope(
        &self,
        cap: &crate::credentials::Cap,
        granted: impl FnOnce(&crate::config::AgentPermissions) -> ProjectScope,
    ) -> ProjectScope {
        if cap.may_create() {
            return ProjectScope::All;
        }
        if !cap.is_valid() {
            return ProjectScope::Deny;
        }
        let Some(principal) = cap.principal() else {
            return ProjectScope::Deny;
        };
        self.session_cfg(principal)
            .await
            .map_or(ProjectScope::Deny, |s| granted(&s.permissions))
    }

    pub(crate) async fn worker_diagnostics_ok(
        &self,
        cap: &crate::credentials::Cap,
        name: &str,
    ) -> bool {
        self.cap_ok(cap, name).await || self.worker_access(cap, name).await.is_some()
    }

    pub async fn session_known(&self, name: &str) -> bool {
        self.live.read().await.contains_key(name) || self.config().await.session(name).is_some()
    }

    #[cfg(test)]
    pub async fn mint_grant(&self, grantor: String) -> Result<String> {
        self.session_operation(self.mint_grant_inner(grantor)).await
    }

    #[cfg(test)]
    async fn mint_grant_inner(&self, grantor: String) -> Result<String> {
        if !self.session_known(&grantor).await {
            bail!("no such session to grant to: {grantor}");
        }
        let cfg = self.config().await;
        let live = self.live.read().await;
        let grantor_state_id = match live.get(&grantor) {
            Some(session) if session.role.is_host() => String::new(),
            Some(session) => session.cfg.state_id.clone(),
            None => cfg
                .session(&grantor)
                .map(|session| session.state_id.clone())
                .unwrap_or_default(),
        };
        if grantor_state_id.is_empty()
            && !live
                .get(&grantor)
                .is_some_and(|session| session.role.is_host())
        {
            bail!("session {grantor} has no stable identity for a grant");
        }
        drop(live);
        self.config_authority
            .mint_grant(
                crate::credentials::AgentCredential {
                    grantor,
                    revoked: Default::default(),
                },
                grantor_state_id,
            )
            .await
    }

    #[cfg(test)]
    pub async fn revoke_grants(&self, grantor: &str) -> Result<()> {
        self.session_operation(self.config_authority.revoke_grants(grantor))
            .await
    }

    /// Revoke the grants of a disappearing session.
    pub async fn invalidate_session(&self, name: &str) {
        self.session_operation(self.config_authority.invalidate_session_credentials(name))
            .await
    }
}

#[cfg(test)]
#[path = "caps_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "permission_tests.rs"]
mod permission_tests;
