//! Recover daemon resources before session reconciliation and credential pruning.
use super::{ConfigAuthority, Services};
use crate::application::worktrees::Worktrees;
use crate::{session::SessionRuntime, storage::layout::LoadedStorage, tmux::Tmux};
use anyhow::Result;
use std::sync::Arc;

pub(crate) async fn start_sessions(
    storage: LoadedStorage,
    services: Arc<Services>,
    tmux: Tmux,
    authority: Arc<ConfigAuthority>,
) -> Result<super::Application> {
    let projects = super::boards::identities(&*authority.read_config().await);
    services.boards.sync_projects(projects).await?;
    services
        .music
        .configure_output(authority.read_config().await.daemon.audio_output.clone());
    let workspace = Arc::new(super::Workspace::new(storage, crate::endpoint::path()));
    let host_records = super::HostRecords::new(workspace.clone(), authority.clone());
    let manager = SessionRuntime::new(
        workspace.session_storage(),
        services.session_services(),
        tmux,
        authority.clone(),
        host_records,
    )
    .await?;
    let application = super::Application {
        sessions: manager.clone(),
        workspace,
        services,
        config_authority: authority,
    };
    // Remove crash-interrupted deletions off the runtime; a stop must not wait on them.
    match crate::sandbox::leftover_detachments() {
        Ok(leftovers) => crate::sandbox::remove_in_background(leftovers),
        Err(error) => tracing::warn!("could not list detached private state: {error:#}"),
    }
    let profiles = crate::profiles::leftover_profile_dirs();
    if !profiles.is_empty() {
        let removal = std::thread::Builder::new()
            .name("slopd-profile-removal".into())
            .spawn(move || {
                for profile in profiles {
                    if let Err(error) = profile.remove() {
                        tracing::warn!("{error:#}");
                    }
                }
            });
        if let Err(error) = removal {
            tracing::warn!("could not start removing leftover app profile directories: {error}");
        }
    }
    // Expired trash leaves `.trash` before configured sessions are reconciled; the
    // trees themselves are deleted in the background like the leftovers above.
    match crate::sandbox::detach_expired_trash() {
        Ok(expired) => {
            if expired.entries() > 0 {
                tracing::info!(
                    "purging {} expired private-state trash entries",
                    expired.entries()
                );
            }
            crate::sandbox::remove_in_background(vec![expired]);
        }
        Err(error) => tracing::warn!("could not purge private-state trash: {error:#}"),
    }
    if let Err(error) = Worktrees::new(&application).recover_worktrees().await {
        tracing::error!("Worktree recovery failed. Records remain: {error:#}");
    }
    if let Err(error) = manager.tmux.ensure_server().await {
        tracing::error!("could not prepare tmux server: {error:#}");
    }
    manager.startup_sync_checked().await?;
    manager.recover_missing_worker_tasks().await?;
    manager.resume_startup_input().await;
    super::finish_gate::FinishGates::new(&application)
        .rearm()
        .await;
    manager.prune_stale_credentials().await;
    super::one_shot::spawn(&application);
    Ok(application)
}
