//! Resolve file-action checkout scopes and coordinate bounded host execution.
//! Application entry points refresh configuration; files owns path and command policy.
use crate::config::Config;
use crate::files::actions::{absolute_path, project_action_path};
use anyhow::{Result, anyhow, bail};
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct FileActions {
    configuration: super::Configuration,
    workspace: Arc<super::Workspace>,
}

impl FileActions {
    pub(crate) fn new(application: &super::Application) -> Self {
        Self {
            configuration: super::Configuration::new(application),
            workspace: application.workspace.clone(),
        }
    }

    pub(crate) async fn git_mutation(
        &self,
        request: crate::shared::wire::GitMutationReq,
    ) -> Result<()> {
        let operation = request
            .operation
            .ok_or_else(|| anyhow!("missing Git operation"))?;
        // Resolve the checkout under the worktree gate so a relocation or removal cannot
        // interleave with the lookup. Git itself runs outside it: a commit runs the
        // repository's hooks for minutes, and every other worktree mutation would wait.
        // Git's own index lock serializes mutations of one checkout; `execute` rechecks the
        // repository root before running anything.
        let directory = {
            let _guard = self.workspace.worktrees.mutation.lock().await;
            let cfg =
                config_for_action_scope(self, &request.project, &request.worktree, "").await?;
            let project = cfg
                .project(&request.project)
                .ok_or_else(|| anyhow!("missing project"))?;
            crate::config::expand(&project.dir)
        };
        // A dropped request must not kill git mid-commit: hooks that stash or hold locks
        // would leave the checkout half-done. The client sees the outcome on the next
        // status refresh.
        tokio::spawn(async move {
            crate::git::mutation::execute(
                std::path::Path::new(&directory),
                &request.expected_root,
                operation,
            )
            .await
        })
        .await
        .map_err(|error| anyhow!("Git mutation task failed: {error}"))?
    }

    pub(crate) async fn file_action(
        &self,
        project: &str,
        worktree: &str,
        raw_path: &str,
        command: &str,
        host: bool,
    ) -> Result<String> {
        self.configuration.reload_if_changed().await;
        file_action(self, project, worktree, raw_path, command, host).await
    }

    pub(crate) async fn check_file_action_scope(
        &self,
        project: &str,
        worktree: &str,
        raw_path: &str,
        host: bool,
    ) -> Result<()> {
        self.configuration.reload_if_changed().await;
        check_file_action_scope(self, project, worktree, raw_path, host).await
    }
}

impl super::launch::Runtime for FileActions {
    async fn check_file_action_scope(
        &self,
        project: &str,
        worktree: &str,
        path: &str,
        host: bool,
    ) -> Result<()> {
        FileActions::check_file_action_scope(self, project, worktree, path, host).await
    }
}
pub(crate) async fn worktree_for_path(
    runtime: &impl super::worktrees::Catalog,
    project: &str,
    raw_path: &str,
) -> Result<String> {
    let cfg = runtime.config().await;
    let Some(p) = cfg.project(project) else {
        return Ok(String::new());
    };
    let path = absolute_path(raw_path)?;
    let path = path.canonicalize().unwrap_or(path);
    let store = runtime.worktree_records();
    Ok(store
        .worktrees
        .iter()
        .filter(|w| !p.id.is_empty() && w.project_id == p.id && path.starts_with(&w.path))
        .max_by_key(|w| w.path.len())
        .map(|w| w.id.clone())
        .unwrap_or_default())
}
pub(crate) async fn config_for_action_scope(
    runtime: &impl super::worktrees::Catalog,
    project: &str,
    worktree: &str,
    path: &str,
) -> Result<Config> {
    let worktree = if worktree.is_empty() {
        "main"
    } else {
        worktree
    };
    if project.trim().is_empty() {
        if worktree != "main" {
            bail!("a project is required to select a worktree");
        }
        return Ok(Config::clone(&*runtime.config().await));
    }
    if !path.trim().is_empty() {
        let inferred = worktree_for_path(runtime, project, path).await?;
        let inferred = if inferred.is_empty() {
            "main"
        } else {
            &inferred
        };
        if inferred != worktree {
            bail!("File action path belongs to a different worktree");
        }
    }
    let mut cfg = Config::clone(&*runtime.config().await);
    let p = cfg
        .projects
        .iter_mut()
        .find(|p| p.name == project)
        .ok_or_else(|| anyhow!("Project {project:?} does not exist."))?;
    *p = crate::worktrees::resolution::resolve(&runtime.worktree_records(), p, worktree).await?;
    Ok(cfg)
}
pub(crate) async fn file_action(
    runtime: &impl super::worktrees::Catalog,
    project: &str,
    worktree: &str,
    raw_path: &str,
    command: &str,
    host: bool,
) -> Result<String> {
    let cfg = config_for_action_scope(runtime, project, worktree, raw_path).await?;
    let (p, s) = crate::files::actions::execution::resolve_file_action(
        &cfg, project, raw_path, command, host,
    )?;
    crate::files::actions::execution::execute_file_action(&cfg, &s, &p).await
}
/// Check that a selected path lies in the chosen checkout of the project, or is absolute for a
/// host action without one. The client prepares and quotes the command; it is never rewritten.
pub(crate) async fn check_file_action_scope(
    runtime: &impl super::worktrees::Catalog,
    project: &str,
    worktree: &str,
    raw_path: &str,
    host: bool,
) -> Result<()> {
    let cfg = config_for_action_scope(runtime, project, worktree, raw_path).await?;
    if host && project.trim().is_empty() {
        absolute_path(raw_path)?;
    } else {
        let p = cfg
            .project(project.trim())
            .ok_or_else(|| anyhow!("Project {project:?} does not exist."))?;
        project_action_path(p, raw_path)?;
    }
    Ok(())
}

impl super::worktrees::Catalog for FileActions {
    async fn config(&self) -> std::sync::Arc<Config> {
        self.configuration.config().await
    }
    fn worktree_records(&self) -> crate::worktrees::Store {
        self.workspace.configuration.records.worktrees()
    }
}
