//! Startup validation and assembly of independently owned workspace stores.
use super::{target::StorageBinding, transaction, workspace::Store};
use crate::config::{Config, HostTerminalCfg, ProjectCfg, SessionCfg, catalog};
use crate::worktrees::Worktree;
use anyhow::{Context, Result, ensure};

/// Validated startup state transfers its accepted indexes into the manager.
#[derive(Debug)]
pub(crate) struct Loaded {
    pub(crate) config: Config,
    pub(crate) binding: StorageBinding,
    pub(crate) stores: Stores,
    pub(crate) library_revision: Option<catalog::Revision>,
}

/// Storage state transferred to the runtime after startup takes the configuration.
pub(crate) struct LoadedStorage {
    pub(crate) binding: StorageBinding,
    pub(crate) stores: Stores,
    pub(crate) library_revision: Option<catalog::Revision>,
}

impl Loaded {
    pub(crate) fn into_parts(self) -> (Config, LoadedStorage) {
        let Self {
            config,
            binding,
            stores,
            library_revision,
        } = self;
        (
            config,
            LoadedStorage {
                binding,
                stores,
                library_revision,
            },
        )
    }
}

#[derive(Debug)]
pub(crate) struct Stores {
    pub(crate) agents: Store<SessionCfg>,
    pub(crate) hosts: Store<HostTerminalCfg>,
    pub(crate) projects: Store<ProjectCfg>,
    pub(crate) worktrees: Store<Worktree>,
}

/// The daemon reserves its endpoints before calling this recovery/loading stage.
pub(crate) async fn load(binding: &StorageBinding) -> Result<Loaded> {
    let gate = std::sync::Arc::new(tokio::sync::Mutex::new(()))
        .lock_owned()
        .await;
    transaction::recover(binding, &gate).await?;
    let (text, new_settings) = match tokio::fs::read_to_string(&binding.settings).await {
        Ok(text) => (text, false),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (String::new(), true),
        Err(error) => return Err(error).context("reading root settings"),
    };
    let mut cfg = crate::config::settings::document::replace(&Config::default(), &text)
        .context("loading machine settings; workspace records belong in separate stores")?
        .candidate;
    // Only first startup provisions a credential. Existing settings must supply
    // one; silently rotating a missing token would conceal a configuration error.
    if new_settings {
        cfg.daemon.token =
            crate::credentials::gen_token().context("creating daemon root credential")?;
    }
    let stores = Stores {
        projects: Store::load(binding).await?,
        agents: Store::load(binding).await?,
        hosts: Store::load(binding).await?,
        worktrees: Store::load(binding).await?,
    };
    cfg.projects = stores.projects.ordered();
    cfg.sessions = stores.agents.ordered();
    cfg.host_terminals = stores.hosts.ordered();
    let anchor = binding.config.join("config.toml");
    let revision = catalog::revision(&anchor).ok();
    cfg.library = Config::load_library_for(&anchor).await?;
    catalog::warn_retired_timers(&binding.config).await;
    // Never accept a revision sampled after loading different catalog contents.
    let library_revision =
        revision.filter(|stamp| catalog::revision(&anchor).ok().as_ref() == Some(stamp));
    crate::config::clamp_loaded_usage_intervals(&mut cfg);
    validate(&cfg, &stores.worktrees.ordered())?;
    if new_settings {
        crate::paths::create_atomic_async(
            &binding.settings,
            &toml::to_string_pretty(&cfg.settings)?,
            Some(0o600),
        )
        .await?;
    }
    Ok(Loaded {
        config: cfg,
        binding: binding.clone(),
        stores,
        library_revision,
    })
}

pub(crate) fn validate(cfg: &Config, worktrees: &[crate::worktrees::Worktree]) -> Result<()> {
    crate::config::validate_loaded(cfg)?;
    crate::config::validate_config(cfg)?;
    // A default whose user preset was deleted or failed to load must not stop the daemon.
    if let Err(error) = crate::config::check_default_presets(None, cfg) {
        tracing::warn!("[defaults] names a missing preset: {error:#}");
    }
    for worktree in worktrees {
        ensure!(
            cfg.projects.iter().any(|p| p.id == worktree.project_id),
            "worktree refers to unknown project identity"
        );
    }
    for session in &cfg.sessions {
        if !session.worktree.is_empty() && session.worktree != "main" {
            let project = cfg
                .project(&session.project)
                .context("agent refers to unknown project")?;
            ensure!(
                worktrees
                    .iter()
                    .any(|w| w.id == session.worktree && w.project_id == project.id),
                "agent refers to unknown or foreign worktree"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "layout_tests.rs"]
mod tests;
