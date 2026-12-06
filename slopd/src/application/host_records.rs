//! Saved host-shell identity and path edits through guarded configuration transactions.
//! Session owns observed live state and stale-run checks; this owner retains no runtime.
use super::{ConfigAuthority, Workspace, config_runtime::ConfigRuntime};
use crate::config::{Config, transactions::ConfigMutation};
use crate::session::SessionRuntime;
use anyhow::{Context, Result, bail};
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct HostRecords {
    workspace: Arc<Workspace>,
    authority: Arc<ConfigAuthority>,
}

pub(crate) struct SavedHostPath {
    pub(crate) project: Option<String>,
    pub(crate) changed: bool,
}

impl HostRecords {
    pub(crate) fn new(workspace: Arc<Workspace>, authority: Arc<ConfigAuthority>) -> Self {
        Self {
            workspace,
            authority,
        }
    }

    pub(crate) async fn remember(
        &self,
        sessions: &Arc<SessionRuntime>,
        name: &str,
        project: &str,
        path: &str,
    ) -> Result<()> {
        self.update(sessions, |cfg| {
            if cfg.session(name).is_some() {
                bail!("host terminal {name} conflicts with an agent session");
            }
            if let Some(tab) = cfg.host_terminals.iter_mut().find(|tab| tab.name == name) {
                tab.project = project.to_string();
                tab.path = path.to_string();
            } else {
                let id = crate::storage_id::allocate(|id| {
                    Ok(cfg.host_terminals.iter().any(|tab| tab.id == id))
                })?;
                cfg.host_terminals.push(crate::config::HostTerminalCfg {
                    id,
                    name: name.to_string(),
                    label: None,
                    project: project.to_string(),
                    path: path.to_string(),
                    autostart: true,
                });
            }
            Ok(((), true))
        })
        .await
    }

    pub(crate) async fn remember_path(
        &self,
        sessions: &Arc<SessionRuntime>,
        name: &str,
        path: &str,
    ) -> Result<SavedHostPath> {
        self.update(sessions, |cfg| {
            let mut outcome = SavedHostPath {
                project: None,
                changed: false,
            };
            if let Some(tab) = cfg.host_terminals.iter_mut().find(|tab| tab.name == name) {
                outcome.project = Some(tab.project.clone());
                if tab.path != path {
                    tab.path = path.to_string();
                    outcome.changed = true;
                }
            }
            let changed = outcome.changed;
            Ok((outcome, changed))
        })
        .await
    }

    /// Saved host tabs named before `check_name` rejected tmux target sigils and
    /// patterns (for example `~dotfiles-zsh` from project `~dotfiles`) would be skipped
    /// by reconciliation. Before the first reconcile, give each such tab a safe name
    /// derived from the old one and move its surviving tmux session along, so the
    /// shell is adopted under the new name instead of lingering as an orphan.
    ///
    /// Stages: list tmux (an unreadable server defers the whole migration to the next
    /// start), plan, move surviving sessions, then commit the records. Moving first keeps
    /// every interruption recoverable: a failed move leaves that tab legacy for the next
    /// start, and a failed commit moves the sessions back. Each moved session carries its
    /// legacy name in a tmux option, so after a crash the next plan finds it under
    /// whatever name it got (including `-N` suffixes) and keeps that name.
    pub(crate) async fn migrate_legacy_names(&self, sessions: &Arc<SessionRuntime>) -> Result<()> {
        let cfg = self.authority.read_config().await.clone();
        if !cfg.host_terminals.iter().any(|tab| legacy_name(&tab.name)) {
            return Ok(());
        }
        // Surviving sessions reserve names and hold the shells to move. Without a
        // listing neither is known, so renaming now could orphan a shell for good.
        let listed = sessions
            .tmux
            .list_checked()
            .await
            .context("listing tmux sessions for legacy host terminal names")?;
        // Sessions an interrupted migration already moved, by the legacy name they
        // carry. Each legacy tab claims at most one, and only an unsaved name.
        let mut moved_earlier: Vec<(String, String)> = Vec::new();
        for name in listed.iter().filter(|name| !name_saved(&cfg, name)) {
            let Some(old) = sessions.tmux.option(name, LEGACY_NAME_OPTION).await else {
                continue;
            };
            if !listed.contains(&old)
                && cfg.host_terminals.iter().any(|tab| tab.name == old)
                && !moved_earlier.iter().any(|(claimed, _)| *claimed == old)
            {
                moved_earlier.push((old, name.clone()));
            }
        }
        let plan = plan_legacy_renames(&cfg, &listed, &moved_earlier);

        // Move surviving shells before the records name them.
        let mut moved = Vec::new();
        let mut renames = Vec::new();
        for rename in plan {
            if rename.move_session {
                // Stamp before moving: the stamp survives the rename and names the
                // record this session belongs to if the commit below never happens.
                let moved_session = match sessions
                    .tmux
                    .set_option(&rename.old, LEGACY_NAME_OPTION, &rename.old)
                    .await
                {
                    Ok(()) => sessions.tmux.rename(&rename.old, &rename.new).await,
                    Err(error) => Err(error),
                };
                if let Err(error) = moved_session {
                    tracing::warn!(
                        "could not move host terminal session {:?} to {:?}; retrying at next start: {error:#}",
                        rename.old,
                        rename.new
                    );
                    continue;
                }
                moved.push((rename.old.clone(), rename.new.clone()));
            }
            renames.push(rename);
        }
        if renames.is_empty() {
            return Ok(());
        }

        let committed = self
            .update(sessions, |cfg| {
                for rename in &renames {
                    if name_saved(cfg, &rename.new) {
                        bail!("host terminal name {:?} became unavailable", rename.new);
                    }
                    if let Some(tab) = cfg
                        .host_terminals
                        .iter_mut()
                        .find(|tab| tab.name == rename.old)
                    {
                        tab.name.clone_from(&rename.new);
                    }
                }
                Ok(((), true))
            })
            .await;
        if let Err(error) = committed {
            // Put the sessions back under the names the records still hold.
            for (old, new) in moved.into_iter().rev() {
                if let Err(undo) = sessions.tmux.rename(&new, &old).await {
                    tracing::warn!(
                        "could not move host terminal session {new:?} back to {old:?}: {undo:#}"
                    );
                }
            }
            return Err(error);
        }
        for rename in renames {
            tracing::info!(
                "renamed saved host terminal {:?} to {:?}",
                rename.old,
                rename.new
            );
        }
        Ok(())
    }

    async fn update<T>(
        &self,
        sessions: &Arc<SessionRuntime>,
        update: impl FnOnce(&mut Config) -> Result<(T, bool)>,
    ) -> Result<T> {
        sessions
            .session_operation(async {
                let runtime = ConfigRuntime::new(
                    sessions.clone(),
                    self.workspace.clone(),
                    self.authority.clone(),
                );
                let (result, prepared) = self
                    .workspace
                    .configuration
                    .prepare(&runtime, ConfigMutation::HostShells, update)
                    .await?;
                if let Some(prepared) = prepared {
                    let workspace = self.workspace.clone();
                    // Commit and publication retain the identity guard even if the caller leaves.
                    sessions
                        .owned_session_operation(async move {
                            workspace.configuration.commit(&runtime, prepared).await
                        })
                        .await?;
                }
                Ok(result)
            })
            .await
    }
}

/// tmux session option naming the legacy host tab whose shell the migration moved.
const LEGACY_NAME_OPTION: &str = "@slopworld_legacy_host_name";

fn legacy_name(name: &str) -> bool {
    crate::session::check_name(name).is_err()
}

fn name_saved(cfg: &Config, name: &str) -> bool {
    cfg.sessions.iter().any(|s| s.name == name)
        || cfg.host_terminals.iter().any(|tab| tab.name == name)
}

/// One legacy host tab's new name, and whether its surviving session must move.
struct LegacyRename {
    old: String,
    new: String,
    move_session: bool,
}

/// Assign each legacy tab a name unused by saved records, tmux, and earlier tabs in
/// this plan. A tab whose shell an interrupted migration already moved keeps that name.
fn plan_legacy_renames(
    cfg: &Config,
    listed: &[String],
    moved_earlier: &[(String, String)],
) -> Vec<LegacyRename> {
    let mut planned = cfg.clone();
    let mut renames = Vec::new();
    for at in 0..planned.host_terminals.len() {
        let Some(old) = planned
            .host_terminals
            .get(at)
            .map(|tab| tab.name.clone())
            .filter(|name| legacy_name(name))
        else {
            continue;
        };
        let (new, move_session) = match moved_earlier.iter().find(|(from, _)| *from == old) {
            Some((_, new)) => (new.clone(), false),
            None => (migrated_name(&planned, listed, &old), listed.contains(&old)),
        };
        if let Some(tab) = planned.host_terminals.get_mut(at) {
            tab.name.clone_from(&new);
        }
        renames.push(LegacyRename {
            old,
            new,
            move_session,
        });
    }
    renames
}

/// A `check_name`-safe name for a legacy host tab, unused by saved records and tmux.
fn migrated_name(cfg: &Config, listed: &[String], old: &str) -> String {
    let base = crate::session::name_slug(old, "shell");
    let taken = |name: &str| name_saved(cfg, name) || listed.iter().any(|listed| listed == name);
    std::iter::once(base.clone())
        .chain((2..).map(|n| format!("{base}-{n}")))
        .find(|name| !taken(name))
        .unwrap_or(base)
}

#[cfg(test)]
#[path = "host_records_tests.rs"]
mod tests;
