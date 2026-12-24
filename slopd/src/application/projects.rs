//! Project catalog policy and checkout relocation coordination.
//! Application operations retain runtime leases through commit and rollback; session
//! adapters supply identity reservation, attachments and configuration transactions.
use crate::config::transactions::{ConfigMutation, PreparedConfigChange};
use crate::config::{Config, ProjectCfg, check_project, expand, validate_mount_paths};
use crate::worktrees::{Store, Worktree, WorktreePhase, directories::CreatedDirectories};
use anyhow::{Context, Result, anyhow, bail};
use serde::Serialize;
use std::path::{Path, PathBuf};

pub(crate) trait ProjectRuntime: crate::worktrees::relocation::Persistence + Sync {
    fn config(&self) -> impl std::future::Future<Output = std::sync::Arc<Config>> + Send;
    fn worktree_records(&self) -> Store;
    fn worktree_attachments(
        &self,
        worktree: &Worktree,
    ) -> impl std::future::Future<Output = Vec<String>> + Send;
    /// Refuses a worktree whose path is in use by Git or a check ([`Worktrees::ensure_idle`]).
    ///
    /// [`Worktrees::ensure_idle`]: super::worktrees::Worktrees::ensure_idle
    fn ensure_idle(
        &self,
        worktree: &Worktree,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    fn prepare(
        &self,
        replacement: ProjectReplacement,
    ) -> impl std::future::Future<Output = Result<Option<PreparedConfigChange>>> + Send;
    fn commit(
        &self,
        prepared: PreparedConfigChange,
        worktrees: Option<&Store>,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    fn after_relocations(&self) -> impl std::future::Future<Output = ()> + Send;
    fn unsaved_project_users(
        &self,
        cfg: &Config,
        project: &str,
    ) -> impl std::future::Future<Output = Vec<String>> + Send;
    fn temporary_project_exists(
        &self,
        name: &str,
    ) -> impl std::future::Future<Output = bool> + Send;
}

/// Running one-shot workers and errands hold their project by name in live state only,
/// so renames and removals wait until they end.
fn check_unsaved_users(name: &str, users: &[String]) -> Result<()> {
    if !users.is_empty() {
        bail!(
            "project {name} still has running temporary agents: {}. Wait for them to finish or stop them first.",
            users.join(", ")
        );
    }
    Ok(())
}

pub(crate) fn list(cfg: &Config) -> Vec<ProjectView> {
    cfg.projects
        .iter()
        .cloned()
        .map(ProjectView::from)
        .collect()
}

pub(crate) fn settle(project: &mut ProjectCfg) {
    if project.temp {
        project.dir = crate::paths::temp_dir(&project.name);
    }
}

/// Independent checkouts must be explicitly removed before their project record.
pub(crate) fn check_removal(cfg: &Config, records: &Store, name: &str) -> Result<()> {
    if let Some(project) = cfg.project(name)
        && !project.id.is_empty()
        && records.worktrees.iter().any(|w| w.project_id == project.id)
    {
        bail!("remove project worktrees explicitly first");
    }
    Ok(())
}

pub(crate) fn add(cfg: &mut Config, p: ProjectCfg) -> Result<()> {
    validate_mount_paths(&p)?;
    if cfg.project(&p.name).is_some() {
        bail!("project {} already exists", p.name);
    }
    cfg.projects.push(p);
    Ok(())
}
/// Validated project edit, prepared before any checkout movement. The session and
/// worktree operation guards keep its source identity stable through application.
pub(crate) struct ProjectReplacement {
    name: String,
    old: ProjectCfg,
    next: ProjectCfg,
}

impl ProjectReplacement {
    fn prepare(cfg: &Config, name: &str, mut next: ProjectCfg) -> Result<Self> {
        let old = cfg
            .project(name)
            .ok_or_else(|| anyhow!("Project {name:?} does not exist."))?;
        if old.temp != next.temp {
            bail!("The daemon cannot change project temporary mode after creation.");
        }
        next.id.clone_from(&old.id);
        // The wire Project carries no flow settings: they stay with the project.
        next.flows.clone_from(&old.flows);
        check_project(&next)?;
        validate_mount_paths(&next)?;
        if next.name != name && cfg.project(&next.name).is_some() {
            bail!("project {} already exists", next.name);
        }
        Ok(Self {
            name: name.to_owned(),
            old: old.clone(),
            next,
        })
    }

    pub(crate) fn apply(self, cfg: &mut Config) -> Result<()> {
        let project = cfg
            .projects
            .iter_mut()
            .find(|p| p.name == self.name)
            .ok_or_else(|| anyhow!("Project {:?} does not exist.", self.name))?;
        anyhow::ensure!(
            project.id == self.old.id,
            "project identity changed during replacement"
        );
        let renamed = self.next.name.clone();
        *project = self.next;
        if renamed != self.name {
            for item in cfg
                .library
                .iter_mut()
                .filter(|item| item.project == self.name)
            {
                item.project.clone_from(&renamed);
            }
            for session in cfg.sessions.iter_mut().filter(|s| s.project == self.name) {
                session.project.clone_from(&renamed);
            }
            for shell in cfg
                .host_terminals
                .iter_mut()
                .filter(|s| s.project == self.name)
            {
                shell.project.clone_from(&renamed);
            }
        }
        Ok(())
    }
}
pub(crate) fn remove(cfg: &mut Config, name: &str) -> Result<()> {
    if cfg.project(name).is_none() {
        bail!("Project {name:?} does not exist.");
    }
    let users: Vec<&str> = cfg
        .sessions
        .iter()
        .filter(|s| s.project == name)
        .map(|s| s.name.as_str())
        .chain(
            cfg.host_terminals
                .iter()
                .filter(|s| s.project == name)
                .map(|s| s.name.as_str()),
        )
        .collect();
    if !users.is_empty() {
        bail!(
            "project {name} still has agents in it: {}. Remove or move them first.",
            users.join(", ")
        );
    }
    let library_users: Vec<&str> = cfg
        .library
        .iter()
        .filter(|item| item.project == name)
        .map(|item| item.name.as_str())
        .collect();
    if !library_users.is_empty() {
        bail!(
            "project {name} is still referenced by library items: {}. Remove or edit them first.",
            library_users.join(", ")
        );
    }
    cfg.projects.retain(|p| p.name != name);
    Ok(())
}
pub(crate) async fn update(runtime: &impl ProjectRuntime, name: &str, p: ProjectCfg) -> Result<()> {
    let cfg = runtime.config().await;
    let replacement = ProjectReplacement::prepare(&cfg, name, p)?;
    if replacement.next.name != name {
        check_unsaved_users(name, &runtime.unsaved_project_users(&cfg, name).await)?;
        if runtime
            .temporary_project_exists(&replacement.next.name)
            .await
        {
            bail!("project {} already exists", replacement.next.name);
        }
    }
    let RelocationPlan {
        store,
        moves,
        mut directories,
    } = plan_relocations(runtime, name, &replacement.old, &replacement.next).await?;
    let mut relocations = crate::worktrees::relocation::Relocations::new(store, moves)?;
    relocations.execute_or_restore(runtime).await?;
    runtime.after_relocations().await;
    let result = runtime.prepare(replacement).await;
    let result = match result {
        Ok(Some(prepared)) => {
            if relocations.has_moves() {
                runtime
                    .commit(prepared, Some(relocations.candidate()))
                    .await
            } else {
                runtime.commit(prepared, None).await
            }
        }
        Ok(None) => Ok(()),
        Err(error) => Err(error),
    };
    if let Err(error) = result {
        return match relocations.rollback(runtime).await {
            Ok(()) => Err(error),
            Err(rollback) => Err(anyhow!(
                "{error:#}; restoring project worktrees also failed: {rollback:#}"
            )),
        };
    }
    directories.commit();
    Ok(())
}

struct RelocationPlan {
    store: Store,
    moves: Vec<(usize, Worktree)>,
    directories: CreatedDirectories,
}

async fn plan_relocations(
    runtime: &impl ProjectRuntime,
    name: &str,
    old_project: &ProjectCfg,
    p: &ProjectCfg,
) -> Result<RelocationPlan> {
    let store = runtime.worktree_records();
    let mut planned = Vec::new();
    let mut directories = CreatedDirectories::default();
    if p.name != name {
        crate::config::project_name_component(&p.name)?;
        let local_root = PathBuf::from(expand(&old_project.dir)).join(".worktrees");
        let local_root = local_root.canonicalize().unwrap_or(local_root);
        for (i, w) in store
            .worktrees
            .iter()
            .enumerate()
            .filter(|(_, w)| w.managed && w.project_id == old_project.id)
        {
            // Project-local worktrees do not depend on the project's display name.
            if Path::new(&w.path).parent() == Some(local_root.as_path()) {
                continue;
            }
            if w.phase != WorktreePhase::Ready {
                bail!(
                    "finish worktree {} recovery before renaming the project",
                    w.id
                );
            }
            let users = runtime.worktree_attachments(w).await;
            if !users.is_empty() {
                bail!(
                    "Worktree {} remains attached to {}. Remove or move these sessions first.",
                    w.name,
                    users.join(", ")
                );
            }
            runtime.ensure_idle(w).await?;
            let old_path = Path::new(&w.path);
            if old_path.file_name().and_then(|s| s.to_str()) != Some(&w.name) {
                bail!("worktree path does not match its recorded name");
            }
            let root = old_path
                .parent()
                .and_then(Path::parent)
                .context("worktree root")?;
            let project_dir = root.join(&p.name);
            directories.create_all(&project_dir)?;
            let dest =
                crate::worktrees::checkout::checked_worktree_destination(&project_dir, &w.name)
                    .await?;
            if std::fs::symlink_metadata(&dest).is_ok() {
                bail!("destination {} already exists", dest.display());
            }
            let mut destination = w.clone();
            destination.path = dest.to_string_lossy().into_owned();
            planned.push((i, destination));
        }
    }
    Ok(RelocationPlan {
        store,
        moves: planned,
        directories,
    })
}

/// Editable project configuration alongside its daemon-expanded directory.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectView {
    #[serde(flatten)]
    pub config: crate::config::ProjectCfg,
    pub expanded_dir: String,
}

impl From<crate::config::ProjectCfg> for ProjectView {
    fn from(mut config: crate::config::ProjectCfg) -> Self {
        // Flow settings change only through the flow routes; the wire Project has no field
        // for them.
        config.flows.clear();
        Self {
            expanded_dir: crate::config::expand(&config.dir),
            config,
        }
    }
}

#[derive(Clone)]
pub(crate) struct Projects {
    app: super::Application,
}

impl Projects {
    fn configuration(&self) -> super::Configuration {
        super::Configuration::new(&self.app)
    }

    pub(crate) fn new(application: &super::Application) -> Self {
        Self {
            app: application.clone(),
        }
    }

    pub(crate) async fn projects(&self) -> Vec<ProjectView> {
        list(&*self.app.config_authority.read_config().await)
    }

    pub(crate) async fn add_project(&self, p: ProjectCfg) -> Result<()> {
        let manager = self.clone();
        self.app
            .sessions
            .owned_session_operation(async move { manager.add_project_inner(p).await })
            .await
    }

    async fn add_project_inner(&self, mut p: ProjectCfg) -> Result<()> {
        let _worktrees = self.app.workspace.worktrees.mutation.lock().await;
        self.configuration().reload_if_changed().await;
        settle(&mut p);
        let config = self.configuration().config().await;
        let retained = self
            .app
            .services
            .boards
            .sync_projects(super::boards::identities(&config))
            .await?;
        loop {
            p.id = self.app.sessions.allocate_project_identity().await?;
            if !retained.contains(&p.id) {
                break;
            }
        }
        check_project(&p)?;
        if self.app.sessions.temporary_project_exists(&p.name).await {
            bail!("project {} already exists", p.name);
        }
        self.configuration()
            .update_cfg(ConfigMutation::Projects, |cfg| add(cfg, p))
            .await?;
        publish(&self.app).await;
        Ok(())
    }

    pub(crate) async fn update_project(&self, name: &str, mut p: ProjectCfg) -> Result<()> {
        settle(&mut p);
        let manager = self.clone();
        let name = name.to_string();
        // The detached owner retains the boundary and rollback plan after caller cancellation.
        self.app
            .sessions
            .owned_session_operation(Box::pin(async move {
                manager.configuration().reload_if_changed().await;
                manager.update_project_inner(&name, p).await?;
                publish(&manager.app).await;
                manager.app.sessions.announce_sessions().await;
                manager
                    .app
                    .services
                    .announce_library(&*manager.configuration().config().await)
                    .await;
                Ok(())
            }))
            .await
    }

    async fn update_project_inner(&self, name: &str, p: ProjectCfg) -> Result<()> {
        let _lock = self.app.workspace.worktrees.mutation.lock().await;
        update(self, name, p).await
    }

    pub(crate) async fn remove_project(&self, name: &str) -> Result<()> {
        let manager = self.clone();
        let name = name.to_owned();
        self.app
            .sessions
            .owned_session_operation(async move { manager.remove_project_inner(&name).await })
            .await
    }

    async fn remove_project_inner(&self, name: &str) -> Result<()> {
        let _worktrees = self.app.workspace.worktrees.mutation.lock().await;
        self.configuration().reload_if_changed().await;
        let cfg = self.configuration().config().await;
        check_removal(
            &cfg,
            &self.app.workspace.configuration.records.worktrees(),
            name,
        )?;
        if cfg.project(name).is_some() {
            check_unsaved_users(
                name,
                &self.app.sessions.unsaved_project_users(&cfg, name).await,
            )?;
        }
        // Read board identity reservations before the project identity disappears.
        self.app
            .services
            .boards
            .sync_projects(super::boards::identities(&cfg))
            .await?;
        self.configuration()
            .update_cfg(ConfigMutation::ProjectReferences, |cfg| remove(cfg, name))
            .await?;
        publish(&self.app).await;
        Ok(())
    }
}

/// Publish from accepted configuration, including callers holding runtime transaction guards.
/// Board identities follow at once; the `projects` push follows from a detached build
/// (see [`CatalogPush`]), so no caller holds its guards through checkout inspection.
pub(crate) async fn publish(app: &super::Application) {
    let projects = list(&*app.config_authority.read_config().await);
    // Project configuration is already committed. Publish it even if SQLite is
    // temporarily unavailable. Startup and every board access repeat this projection.
    let ids = projects
        .iter()
        .map(|p| (p.config.id.clone(), p.config.name.clone()))
        .collect();
    if let Err(error) = app.services.boards.sync_projects(ids).await {
        tracing::warn!("refreshing project boards: {error:#}");
    }
    app.services.projects_push.request(app);
}

/// The project catalog with every project's inspected checkouts, from one configuration
/// snapshot. Each call runs two Git children per checkout.
///
/// Builds run one at a time and number themselves in that order, whether they serve a
/// push, a connect's snapshot or an HTTP read: these reach a client by different paths,
/// so the client keeps the highest revision and drops an older one that arrives late
/// (an external branch switch sends no push that would repair it).
pub(crate) async fn catalog(app: &super::Application) -> Catalog {
    let mut builds = app.services.projects_push.builds.lock().await;
    *builds += 1;
    let revision = *builds;
    #[cfg(test)]
    app.services.projects_push.paused().await;
    let projects = list(&*app.config_authority.read_config().await);
    let configs: Vec<_> = projects.iter().map(|p| p.config.clone()).collect();
    let checkouts = super::worktrees::Worktrees::new(app)
        .project_checkouts(&configs)
        .await;
    Catalog {
        projects,
        checkouts,
        revision,
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Catalog {
    pub projects: Vec<ProjectView>,
    /// Aligned with `projects`; empty where a reader asked for projects only.
    pub checkouts: Vec<super::worktrees::ProjectCheckouts>,
    /// Build order from 1 (`catalog`); 0 for a projects-only read, which has no checkouts.
    pub revision: u64,
}

/// Coalesces `projects` pushes. A request starts one detached build when none runs; a
/// request during a build makes it build again once it emits, so the last push always
/// follows the last change and a burst of changes costs at most two inspections.
#[derive(Default)]
pub(crate) struct CatalogPush {
    state: std::sync::Mutex<PushState>,
    /// The last catalog revision; held through a build so builds run in revision order.
    builds: tokio::sync::Mutex<u64>,
    /// Tests: park the next build once numbered, as if its inspection were slow.
    #[cfg(test)]
    pause: std::sync::Mutex<
        Option<(
            std::sync::Arc<tokio::sync::Notify>,
            std::sync::Arc<tokio::sync::Notify>,
        )>,
    >,
}

#[derive(Default)]
struct PushState {
    building: bool,
    requested: bool,
}

impl CatalogPush {
    fn request(&self, app: &super::Application) {
        if !self.claim() {
            return;
        }
        let app = app.clone();
        tokio::spawn(async move {
            let _reset = ResetOnPanic(app.services.clone());
            while app.services.projects_push.take_request() {
                let Catalog {
                    projects,
                    checkouts,
                    revision,
                } = catalog(&app).await;
                app.services.emit(super::Event::Projects {
                    projects,
                    checkouts,
                    revision,
                });
            }
        });
    }

    #[cfg(test)]
    async fn paused(&self) {
        let pause = self.pause.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some((reached, release)) = pause {
            reached.notify_one();
            release.notified().await;
        }
    }

    /// Records a request; true when the caller must start the build.
    fn claim(&self) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.requested = true;
        !std::mem::replace(&mut state.building, true)
    }

    /// Claims the pending request, or ends the build when there is none.
    /// Called only by the build, which owns `building` while it runs.
    fn take_request(&self) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.building = std::mem::take(&mut state.requested);
        state.building
    }
}

/// A panicking build must not leave every later request waiting on it.
struct ResetOnPanic(std::sync::Arc<super::Services>);

impl Drop for ResetOnPanic {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let mut state = self
                .0
                .projects_push
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            state.building = false;
        }
    }
}

#[cfg(test)]
#[path = "projects_tests.rs"]
mod tests;

impl crate::application::projects::ProjectRuntime for Projects {
    async fn config(&self) -> std::sync::Arc<Config> {
        self.configuration().config().await
    }
    fn worktree_records(&self) -> crate::worktrees::Store {
        self.app.workspace.configuration.records.worktrees()
    }
    async fn worktree_attachments(&self, worktree: &crate::worktrees::Worktree) -> Vec<String> {
        self.app.sessions.worktree_attachments(worktree).await
    }
    async fn ensure_idle(&self, worktree: &crate::worktrees::Worktree) -> Result<()> {
        super::worktrees::Worktrees::new(&self.app)
            .ensure_idle(worktree)
            .await
    }
    async fn prepare(
        &self,
        replacement: crate::application::projects::ProjectReplacement,
    ) -> Result<Option<crate::config::transactions::PreparedConfigChange>> {
        // Saving a project, even unchanged, is the documented repair for its cache links.
        let id = replacement.next.id.clone();
        self.configuration()
            .prepare_cfg_change(ConfigMutation::ProjectReferences, |cfg| {
                replacement.apply(cfg)?;
                Ok(((), true))
            })
            .await
            .map(|((), prepared)| prepared.map(|prepared| prepared.relink(&id)))
    }
    async fn commit(
        &self,
        prepared: crate::config::transactions::PreparedConfigChange,
        worktrees: Option<&crate::worktrees::Store>,
    ) -> Result<()> {
        if let Some(store) = worktrees {
            self.configuration()
                .commit_project_relocation(prepared, store)
                .await
        } else {
            self.configuration().commit_prepared_cfg(prepared).await
        }
    }
    async fn unsaved_project_users(&self, cfg: &Config, project: &str) -> Vec<String> {
        self.app.sessions.unsaved_project_users(cfg, project).await
    }
    async fn temporary_project_exists(&self, name: &str) -> bool {
        self.app.sessions.temporary_project_exists(name).await
    }
    async fn after_relocations(&self) {
        #[cfg(test)]
        {
            let pause = self
                .app
                .workspace
                .worktrees
                .relocation_pause
                .lock()
                .unwrap()
                .take();
            if let Some((reached, release)) = pause {
                reached.notify_one();
                release.notified().await;
            }
        }
    }
}
impl crate::worktrees::relocation::Persistence for Projects {
    async fn save_worktree_records(&self, store: &crate::worktrees::Store) -> Result<()> {
        self.app.workspace.configuration.save_worktrees(store).await
    }
}
