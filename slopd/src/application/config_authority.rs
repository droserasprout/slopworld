//! Accepted configuration and credential publication for the application.
//! Session adapters retain identity guards and validate live constraints; transactions
//! own persistence. Readers share this owner's single accepted configuration lock.
use crate::config::Config;
use anyhow::Result;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use tokio::sync::{RwLock, broadcast};

/// Internal notifications for rechecking connected clients’ credentials.
#[derive(Debug, Clone)]
pub(crate) enum AuthChange {
    CredentialsRevoked,
    RootTokenChanged,
}
/// One accepted settings lock, persisted credentials, and credential invalidation epochs.
pub(crate) struct ConfigAuthority {
    config: Arc<RwLock<Config>>,
    // Published credentials. Every authenticated request reads this; writers hold it
    // only to swap in a store that has already been persisted.
    grants: Arc<RwLock<crate::credentials::CredentialStore>>,
    // Serializes credential mutations and their synchronous disk writes.
    grants_persist: Arc<tokio::sync::Mutex<()>>,
    #[cfg(test)]
    grants_persist_pause: std::sync::Mutex<Option<GrantsPersistPause>>,
    auth_generation: AtomicU64,
    root_generation: AtomicU64,
    changes: broadcast::Sender<AuthChange>,
}

#[cfg(test)]
type GrantsPersistPause = (Arc<tokio::sync::Notify>, std::sync::mpsc::Receiver<()>);

impl ConfigAuthority {
    pub(crate) fn new(config: Config, grants: crate::credentials::CredentialStore) -> Self {
        let (changes, _) = broadcast::channel(16);
        Self {
            config: Arc::new(RwLock::new(config)),
            grants: Arc::new(RwLock::new(grants)),
            grants_persist: Default::default(),
            #[cfg(test)]
            grants_persist_pause: Default::default(),
            auth_generation: AtomicU64::new(0),
            root_generation: AtomicU64::new(0),
            changes,
        }
    }

    /// Apply one credential change to a copy of the published store, persist it on a
    /// blocking thread, then publish the copy. Authentication keeps resolving the
    /// previous store during the write. The copy is published whether or not the
    /// change succeeded: the store's own rollback (a failed mint) or fail-closed
    /// handling (a failed revoke) already left it in the state to publish. The owned
    /// blocking task holds the persist gate through publication, so a cancelled
    /// caller cannot let a later change start from a stale copy.
    async fn mutate_grants<T: Send + 'static>(
        &self,
        change: impl FnOnce(&mut crate::credentials::CredentialStore) -> T + Send + 'static,
    ) -> T {
        let gate = self.grants_persist.clone().lock_owned().await;
        let mut next = self.grants.read().await.clone();
        let grants = self.grants.clone();
        #[cfg(test)]
        let pause = self
            .grants_persist_pause
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        #[expect(
            clippy::expect_used,
            reason = "propagate a panic from the credential writer"
        )]
        tokio::task::spawn_blocking(move || {
            let _gate = gate;
            #[cfg(test)]
            if let Some((reached, release)) = pause {
                reached.notify_one();
                release.recv().unwrap_or_default();
            }
            let result = change(&mut next);
            *grants.blocking_write() = next;
            result
        })
        .await
        .expect("credential writer panicked")
    }

    #[cfg(test)]
    pub(crate) fn pause_grants_persist(
        &self,
    ) -> (Arc<tokio::sync::Notify>, std::sync::mpsc::Sender<()>) {
        let reached = Arc::new(tokio::sync::Notify::new());
        let (release, wait) = std::sync::mpsc::channel();
        *self.grants_persist_pause.lock().unwrap() = Some((reached.clone(), wait));
        (reached, release)
    }

    /// Return an owned snapshot so callers cannot retain the config lock across I/O.
    pub(crate) async fn snapshot(&self) -> Config {
        self.read_config().await.clone()
    }

    pub(crate) async fn read_config(&self) -> tokio::sync::RwLockReadGuard<'_, Config> {
        self.config.read().await
    }

    pub(crate) fn daemon_settings(&self) -> crate::config::DaemonSettings {
        crate::config::DaemonSettings::new(self.config.clone())
    }

    /// Caller retains the transaction gate and session identity guard through publication.
    pub(crate) async fn publish_config(
        &self,
        change: crate::config::transactions::ConfigChange,
    ) -> String {
        let token = change.new.daemon.token.clone();
        let mut config = self.config.write().await;
        *config = change.new;
        if change.root_token_changed {
            self.invalidate_auth(AuthChange::RootTokenChanged);
        }
        token
    }

    #[cfg(test)]
    pub(crate) async fn write(&self) -> tokio::sync::RwLockWriteGuard<'_, Config> {
        self.config.write().await
    }

    pub(crate) fn root_generation(&self) -> u64 {
        self.root_generation.load(Ordering::Acquire)
    }

    /// Whether a credential that `auth` admitted still holds: it is not revoked and,
    /// for a root credential, the root token has not rotated since `generation`.
    /// Requests that wait for the session boundary recheck this once they hold it.
    pub(crate) fn still_admits(
        &self,
        cap: &crate::credentials::Cap,
        generation: Option<u64>,
    ) -> bool {
        cap.is_valid() && generation.is_none_or(|generation| generation == self.root_generation())
    }

    /// The root generation together with the root token it belongs to. Publication bumps
    /// the generation under the config write lock, so reading both under one read guard
    /// can never pair an old generation with a new token.
    pub(crate) async fn root_identity(&self) -> (u64, String) {
        let config = self.read_config().await;
        (self.root_generation(), config.daemon.token.clone())
    }

    pub(crate) fn auth_generation(&self) -> u64 {
        self.auth_generation.load(Ordering::Acquire)
    }

    pub(crate) fn auth_changes(&self) -> broadcast::Receiver<AuthChange> {
        self.changes.subscribe()
    }

    fn invalidate_auth(&self, change: AuthChange) {
        if matches!(change, AuthChange::RootTokenChanged) {
            self.root_generation.fetch_add(1, Ordering::AcqRel);
        }
        self.auth_generation.fetch_add(1, Ordering::AcqRel);
        drop(self.changes.send(change));
    }

    /// Admission samples the credential epoch before and after resolution. A token
    /// cloned before a concurrent rotation must not authorize the newer epoch.
    pub(crate) async fn resolve_cap(
        &self,
        presented: Option<&str>,
    ) -> Option<crate::credentials::Cap> {
        let root = self.config.read().await.daemon.token.clone();
        self.grants.read().await.resolve(presented, &root)
    }

    /// Session adapter supplies identities validated under its operation guard.
    /// Retain that guard through minting, revocation, or session invalidation.
    #[cfg(test)]
    pub(crate) async fn mint_grant(
        &self,
        grant: crate::credentials::AgentCredential,
        grantor_state_id: String,
        session_state_ids: std::collections::BTreeMap<String, String>,
    ) -> Result<String> {
        self.mutate_grants(move |grants| {
            grants.mint_persisted(grant, grantor_state_id, session_state_ids)
        })
        .await
    }
    /// Lifecycle supplies a non-host identity under the session operation guard.
    pub(crate) async fn mint_launch_credential(
        &self,
        name: &str,
        state_id: &str,
    ) -> Result<String> {
        anyhow::ensure!(
            !state_id.is_empty(),
            "launch credential requires a stable identity"
        );
        self.revoke_launch_credentials(name).await?;
        let (name, state_id) = (name.to_owned(), state_id.to_owned());
        self.mutate_grants(move |grants| grants.mint_launch(&name, &state_id))
            .await
    }

    /// Revoke matching credentials and notify connected clients when any were removed.
    async fn revoke_grants_where(
        &self,
        revoke: impl FnOnce(&mut crate::credentials::CredentialStore) -> Result<bool> + Send + 'static,
    ) -> Result<bool> {
        let (result, changed) = self
            .mutate_grants(move |grants| {
                let count = grants.count();
                let result = revoke(grants);
                (result, grants.count() < count)
            })
            .await;
        if changed {
            self.invalidate_auth(AuthChange::CredentialsRevoked);
        }
        result
    }

    pub(crate) async fn revoke_launch_credentials(&self, name: &str) -> Result<()> {
        let name = name.to_owned();
        self.revoke_grants_where(move |grants| grants.revoke_launch(&name))
            .await
            .map(|_| ())
    }

    pub(crate) async fn prune_absent_launch_credentials(
        &self,
        panes: &std::collections::HashSet<String>,
    ) -> Result<bool> {
        let panes = panes.clone();
        self.mutate_grants(move |grants| grants.prune_absent_launches(&panes))
            .await
    }

    /// Startup only, after session adoption and before client admission.
    pub(crate) async fn prune_stale_credentials(
        &self,
        state_ids: &std::collections::HashMap<String, String>,
        host_sessions: &std::collections::HashSet<String>,
    ) -> Result<bool> {
        let (state_ids, host_sessions) = (state_ids.clone(), host_sessions.clone());
        self.mutate_grants(move |grants| grants.prune_stale(&state_ids, &host_sessions))
            .await
    }
    #[cfg(test)]
    pub(crate) async fn grant_count(&self) -> usize {
        self.grants.read().await.count()
    }
    #[cfg(test)]
    pub(crate) fn grants_for_test(&self) -> &RwLock<crate::credentials::CredentialStore> {
        &self.grants
    }
    #[cfg(test)]
    pub(crate) async fn revoke_grants(&self, grantor: &str) -> Result<()> {
        let grantor = grantor.to_owned();
        self.revoke_grants_where(move |grants| grants.try_revoke_grantor(&grantor))
            .await
            .map(|_| ())
    }

    pub(crate) async fn invalidate_session_credentials(&self, name: &str) {
        let owned = name.to_owned();
        if let Err(error) = self
            .revoke_grants_where(move |grants| grants.try_invalidate_session(&owned))
            .await
        {
            tracing::error!("persisting credentials invalidated with session {name}: {error:#}");
        }
    }
}

#[cfg(test)]
#[path = "config_authority_tests.rs"]
mod tests;
