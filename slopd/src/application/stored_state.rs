//! Stored private-state and cache administration; sandbox owns filesystem policy.
//! Deletion detaches entries under the session boundary, then removes them outside it.
use super::{Application, Configuration};
use crate::config::Config;
use crate::credentials::Cap;
use anyhow::{Result, anyhow};
use futures::{StreamExt, TryStreamExt, stream};

/// `owners` are every agent that owns private state, temporary ones included
/// (`SessionRuntime::agent_owners`), so a running worker's state is never listed as orphaned.
pub(crate) async fn stored_states(
    cfg: std::sync::Arc<Config>,
    owners: Vec<crate::config::SessionCfg>,
    measure_sizes: bool,
) -> Result<Vec<crate::sandbox::StoredState>> {
    let entries = tokio::task::spawn_blocking(move || {
        let mut entries = crate::sandbox::stored_states(&owners, false);
        entries.extend(crate::sandbox::cache::inventory(&cfg.projects, false));
        entries
    })
    .await
    .map_err(|e| anyhow!("scanning private state: {e}"))?;
    if !measure_sizes {
        return Ok(entries);
    }
    measure_entries(entries, crate::sandbox::measure_stored_entry).await
}

// Bound blocking filesystem walks per request and retain inventory order regardless
// of completion order. Cancellation drops queued work; admitted read-only walks finish.
async fn measure_entries(
    entries: Vec<crate::sandbox::StoredState>,
    measure: impl Fn(crate::sandbox::StoredState) -> crate::sandbox::StoredState
    + Clone
    + Send
    + 'static,
) -> Result<Vec<crate::sandbox::StoredState>> {
    let mut measured: Vec<_> =
        stream::iter(entries.into_iter().enumerate().map(|(index, entry)| {
            let measure = measure.clone();
            async move {
                tokio::task::spawn_blocking(move || measure(entry))
                    .await
                    .map(|entry| (index, entry))
                    .map_err(|e| anyhow!("measuring private state: {e}"))
            }
        }))
        .buffer_unordered(4)
        .try_collect()
        .await?;
    measured.sort_unstable_by_key(|(index, _)| *index);
    Ok(measured.into_iter().map(|(_, entry)| entry).collect())
}

/// Run blocking detachment only from an owned lifecycle operation. The outer owned
/// task awaits the worker to completion, so cancelling the requester cannot unlock
/// reset/restore while the filesystem worker is still renaming entries.
async fn cleanup<T: Send + 'static>(
    action: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(move || {
        #[cfg(test)]
        tests::pause_cleanup();
        action()
    })
    .await
    .map_err(|e| anyhow!("cleaning up private state: {e}"))?
}

/// Runs to completion even if the requester goes away; failures await the startup sweep.
async fn remove_detached(detached: crate::sandbox::Detached) -> Result<()> {
    tokio::task::spawn_blocking(move || {
        #[cfg(test)]
        tests::pause_removal();
        detached.remove()
    })
    .await
    .map_err(|e| anyhow!("removing private state: {e}"))??;
    Ok(())
}

/// Rechecked once the session boundary is held, before anything is detached.
pub(crate) struct Requester {
    pub(crate) cap: Cap,
    pub(crate) root_generation: Option<u64>,
}

/// The credential lapsed while waiting for the session boundary; nothing was detached.
#[derive(Debug)]
pub(crate) struct CapabilityRevoked;

impl std::fmt::Display for CapabilityRevoked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("capability revoked")
    }
}

impl std::error::Error for CapabilityRevoked {}

impl Requester {
    fn revalidate(&self, application: &Application) -> Result<()> {
        if application
            .config_authority
            .still_admits(&self.cap, self.root_generation)
        {
            Ok(())
        } else {
            Err(CapabilityRevoked.into())
        }
    }
}

pub(crate) async fn empty_trash(application: &Application, requester: Requester) -> Result<()> {
    let owner = application.clone();
    let detached = application
        .sessions
        .owned_session_operation(async move {
            requester.revalidate(&owner)?;
            cleanup(crate::sandbox::detach_trash).await
        })
        .await?;
    remove_detached(detached).await
}

pub(crate) async fn delete_stored_state(
    application: &Application,
    requester: Requester,
    kind: &str,
    key: &str,
) -> Result<()> {
    let owner = application.clone();
    let configuration = Configuration::new(application);
    let kind = kind.to_string();
    let key = key.to_string();
    let detached = application
        .sessions
        .owned_session_operation(async move {
            requester.revalidate(&owner)?;
            configuration.reload_if_changed().await;
            // Snapshot ownership after acquiring the lifecycle boundary: a queued
            // deletion must observe any agent creation that preceded its admission,
            // temporary workers and errands included.
            let owners = owner.sessions.agent_owners().await;
            cleanup(move || crate::sandbox::detach_stored_state(&kind, &key, &owners)).await
        })
        .await?;
    remove_detached(detached).await
}

#[cfg(test)]
#[path = "stored_state_tests.rs"]
mod tests;
