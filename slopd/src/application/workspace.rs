//! Daemon workspace storage and mutation serialization, constructed by application startup.
//! Transactions own persistence; session adapters retain live-operation guards before
//! taking the worktree gate, then the persistence gate. Endpoint publication stays
//! inside the configuration transaction so credentials follow committed settings.
use crate::config::transactions::{Transactions, records::Records};
use crate::storage::layout::LoadedStorage;
use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(test)]
use std::sync::Mutex;
#[cfg(test)]
use tokio::sync::Notify;

pub(crate) struct Workspace {
    pub(crate) configuration: Transactions,
    endpoint_path: PathBuf,
    /// Fallback session activity ages; tests give each runtime its own file.
    activity_path: PathBuf,
    pub(crate) worktrees: WorktreeState,
}

#[derive(Default)]
pub(crate) struct WorktreeState {
    pub(crate) mutation: tokio::sync::Mutex<()>,
    /// Removal-only: the branch retention recheck and its deletion, taken with no session
    /// boundary or `mutation` held (see `remove_worktree_checkout`).
    pub(crate) branch_deletion: tokio::sync::Mutex<()>,
    /// One lander at a time (`application/landing.rs`), taken with no session boundary or
    /// `mutation` held; removal takes those itself.
    pub(crate) landing: tokio::sync::Mutex<()>,
    /// The worktree a land or rebase works in ([`WorktreeState::occupy`]).
    occupied: std::sync::Mutex<Option<String>>,
    #[cfg(test)]
    pub(crate) relocation_pause: Mutex<Option<(Arc<Notify>, Arc<Notify>)>>,
}

/// Keeps a worktree where it is while Git runs in it with neither guard held.
pub(crate) struct Occupied<'a>(&'a WorktreeState);

impl Drop for Occupied<'_> {
    fn drop(&mut self) {
        *self.0.occupied() = None;
    }
}

impl WorktreeState {
    /// Claims the worktree `id` for a land or rebase until the guard drops. The caller holds
    /// `landing` for as long, and `mutation` while it selects the record and claims it, so
    /// no move is between its check and its rename.
    pub(crate) fn occupy(&self, id: &str) -> Occupied<'_> {
        *self.occupied() = Some(id.to_owned());
        Occupied(self)
    }

    /// Whether a land or rebase works in the worktree `id`. The caller holds `mutation`.
    pub(crate) fn is_occupied(&self, id: &str) -> bool {
        self.occupied().as_deref() == Some(id)
    }

    fn occupied(&self) -> std::sync::MutexGuard<'_, Option<String>> {
        self.occupied
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Workspace {
    pub(crate) fn new(storage: LoadedStorage, endpoint_path: PathBuf) -> Self {
        let LoadedStorage {
            binding,
            stores,
            library_revision,
        } = storage;
        Self::from_transactions(
            Transactions::new(Records::new(binding, stores), library_revision),
            endpoint_path,
            crate::activity::cache_path(),
        )
    }

    pub(crate) fn from_transactions(
        configuration: Transactions,
        endpoint_path: PathBuf,
        activity_path: PathBuf,
    ) -> Self {
        Self {
            configuration,
            endpoint_path,
            activity_path,
            worktrees: WorktreeState::default(),
        }
    }

    /// Startup handoff; runtime receives locations and accepted reads, not transaction access.
    pub(crate) fn session_storage(self: &Arc<Self>) -> crate::session::RuntimeStorage {
        crate::session::RuntimeStorage {
            identities: super::WorkspaceIdentities::new(&self.configuration.records.binding),
            worktrees: self.configuration.records.worktree_catalog(),
            activity_cache: crate::activity::ActivityCache::load(self.activity_path.clone()),
            #[cfg(test)]
            workspace: self.clone(),
        }
    }

    pub(crate) fn settings_path(&self) -> &Path {
        &self.configuration.records.binding.settings
    }

    pub(crate) async fn update_endpoint(&self, token: &str) {
        if let Err(error) = crate::endpoint::update_token(&self.endpoint_path, token).await {
            tracing::warn!(
                "The daemon accepted the config but could not update the endpoint descriptor: {error:#}"
            );
        }
    }
}
