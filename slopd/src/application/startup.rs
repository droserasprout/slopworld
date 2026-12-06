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
        .configure_output(authority.read_config().await.daemon.audio_output.clone())
        .await;
    let workspace = Arc::new(super::Workspace::new(storage, crate::endpoint::path()));
    let host_records = super::HostRecords::new(workspace.clone(), authority.clone());
    let manager = SessionRuntime::new(
        workspace.session_storage(),
        services.session_services(),
        tmux,
        authority.clone(),
        host_records.clone(),
    )
    .await?;
    let application = super::Application {
        sessions: manager.clone(),
        workspace,
        services,
        config_authority: authority,
    };
    // Deletions a crash interrupted are invisible to reconciliation, inventory and
    // restore, so removing them (possibly large trees) runs beside startup.
    match crate::sandbox::leftover_detachments() {
        Ok(leftovers) if !leftovers.is_empty() => {
            drop(tokio::task::spawn_blocking(move || {
                for leftover in leftovers {
                    if let Err(error) = leftover.remove() {
                        tracing::error!("{error:#}");
                    }
                }
            }));
        }
        Ok(_) => {}
        Err(error) => tracing::warn!("could not list detached private state: {error:#}"),
    }
    // The rest of filesystem recovery finishes before configured sessions are reconciled.
    match crate::sandbox::purge_trash() {
        Ok(n) if n > 0 => tracing::info!("purged {n} expired private-state trash entries"),
        Ok(_) => {}
        Err(error) => tracing::warn!("could not purge private-state trash: {error:#}"),
    }
    if let Err(error) = Worktrees::new(&application).recover_worktrees().await {
        tracing::error!("Worktree recovery failed. Records remain: {error:#}");
    }
    if let Err(error) = manager.tmux.ensure_server().await {
        tracing::error!("could not prepare tmux server: {error:#}");
    }
    if let Err(error) = host_records.migrate_legacy_names(&manager).await {
        tracing::error!("could not rename legacy host terminals: {error:#}");
    }
    manager.sync_from_config_checked().await?;
    manager.recover_missing_worker_tasks().await?;
    manager.prune_stale_credentials().await;
    Ok(application)
}
