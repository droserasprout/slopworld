//! Worktree catalog lifecycle, recovery, and publication.
//! Application operations retain runtime leases through cancellation; session adapters
//! supply guards, configuration transactions and live attachment identity.
use crate::config::{Config, ProjectCfg, expand};
use crate::flows::events::{Actor, EventKind};
use crate::worktrees::checkout::{
    RemovalOptions, checked_worktree_destination, create_managed_worktree_path,
    remove_worktree_checkout, validate_external_worktree,
};
use crate::worktrees::directories::CreatedDirectories;
use crate::worktrees::land::{GitCall, GitLog, sweep_ignored};
use crate::worktrees::{Store, Worktree, WorktreePhase, git};
use anyhow::{Context, Result, anyhow, bail};
use futures::StreamExt;
use serde::Deserialize;
use std::path::{Path, PathBuf};
#[derive(Clone, Deserialize)]
pub(crate) struct WorktreeRequest {
    pub project: String,
    #[serde(default)]
    pub name: String,
    /// Names an unnamed managed worktree: this, or the first free `NAME-2`, `NAME-3`.
    #[serde(default)]
    pub base_name: String,
    #[serde(default)]
    pub base: String,
    /// An existing external checkout path. An empty path allocates a managed worktree.
    #[serde(default)]
    pub path: String,
    /// Who asks, resolved when the request is admitted; `worktree.created` records it.
    /// Never read from the wire: the daemon until a caller sets it.
    #[serde(skip, default = "daemon")]
    pub actor: Actor,
}

fn daemon() -> Actor {
    Actor::Daemon
}

impl Default for WorktreeRequest {
    fn default() -> Self {
        Self {
            project: String::new(),
            name: String::new(),
            base_name: String::new(),
            base: String::new(),
            path: String::new(),
            actor: Actor::Daemon,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct WorktreeView {
    pub worktree: Worktree,
    pub branch: String,
    pub head: String,
    pub attachments: Vec<String>,
}

/// One project's inspected checkouts, main first, as the `projects` push carries them.
#[derive(Clone, Debug)]
pub(crate) struct ProjectCheckouts {
    pub project: String,
    pub worktrees: Vec<WorktreeView>,
}

/// What a removal's sweep of ignored files did.
#[derive(Debug)]
pub(crate) struct Swept {
    pub calls: Vec<GitCall>,
    pub done: bool,
}

struct PreparedWorktree {
    root: PathBuf,
    project: ProjectCfg,
    branch: String,
    base: String,
    worktree: Worktree,
    actor: Actor,
}

/// Concurrent worktree inspections per listing; each runs two short Git children.
const INSPECTION_CONCURRENCY: usize = 8;

/// The guarded steps of the operations below. Callers retain session and catalog guards
/// through commit, recovery, or rollback; the listings and `inspect_worktree` need none.
impl Worktrees {
    pub(crate) async fn worktree_list(&self, project: &str) -> Result<Vec<WorktreeView>> {
        let cfg = self.config().await;
        let p = cfg
            .project(project)
            .ok_or_else(|| anyhow!("no project {project}"))?;
        let mut listed = self.project_checkouts(std::slice::from_ref(p)).await;
        Ok(listed.pop().map(|p| p.worktrees).unwrap_or_default())
    }

    /// The checkouts of exactly these projects in their order, main first, from one record
    /// and session snapshot.
    /// Inspection overlaps across projects, so the catalog costs one pass of Git children.
    pub(crate) async fn project_checkouts(&self, projects: &[ProjectCfg]) -> Vec<ProjectCheckouts> {
        let records = self.worktree_records().worktrees;
        // Rows stay grouped by project, each group led by its main checkout.
        let mut rows = Vec::new();
        for (index, p) in projects.iter().enumerate() {
            rows.push((
                index,
                p.name.clone(),
                Worktree {
                    id: "main".into(),
                    project_id: p.id.clone(),
                    name: "main".into(),
                    path: expand(&p.dir),
                    phase: WorktreePhase::Ready,
                    ..Default::default()
                },
            ));
            rows.extend(
                records
                    .iter()
                    .filter(|w| !p.id.is_empty() && w.project_id == p.id)
                    .map(|w| (index, p.name.clone(), w.clone())),
            );
        }
        // Each inspection runs Git children; a project with many worktrees must not pay for
        // them one after another. `buffered` keeps the catalog order.
        let inspected: Vec<_> = futures::stream::iter(rows)
            .map(|(index, project, mut w)| async move {
                let (branch, head) = crate::worktrees::inspection::inspect(&mut w).await;
                (index, project, w, branch, head)
            })
            .buffered(INSPECTION_CONCURRENCY)
            .collect()
            .await;
        // A main checkout's users are the project's sessions in its directory.
        let sessions = if projects.is_empty() {
            Vec::new()
        } else {
            self.app.sessions.views().await
        };
        let mut result: Vec<ProjectCheckouts> = Vec::with_capacity(projects.len());
        for (index, project, w, branch, head) in inspected {
            if result.len() == index {
                result.push(ProjectCheckouts {
                    project: project.clone(),
                    worktrees: Vec::new(),
                });
            }
            let attachments = if w.id == "main" {
                let path = Path::new(&w.path);
                sessions
                    .iter()
                    .filter(|s| s.project == project && Path::new(&expand(&s.dir)) == path)
                    .map(|s| s.name.clone())
                    .collect()
            } else {
                self.app.sessions.worktree_attachments(&w).await
            };
            if let Some(entry) = result.last_mut() {
                entry.worktrees.push(WorktreeView {
                    worktree: w,
                    branch,
                    head,
                    attachments,
                });
            }
        }
        result
    }

    /// Under the exclusive boundary and catalog guard: no session may attach to the
    /// checkout once its `Removing` record is durable, and no other worktree operation
    /// selects it, so Git checks and deletion can then run with neither held.
    /// `None`: the record was a stranded relocation, which a forced removal only forgets.
    async fn claim_removal(
        &self,
        project: &str,
        selector: &str,
        options: RemovalOptions,
        actor: Actor,
    ) -> Result<Option<WorktreeRemoval>> {
        let mut removal = self
            .prepare_worktree_removal(project, selector, options, actor)
            .await?;
        if removal.worktree.phase == WorktreePhase::Relocating {
            removal.forget(self).await?;
            self.publish_projects().await;
            return Ok(None);
        }
        removal.record_intent(self).await?;
        Ok(Some(removal))
    }

    /// Under the catalog guard: retire or restore the `Removing` record, then publish.
    async fn publish_removal(&self, removal: WorktreeRemoval, result: Result<()>) -> Result<()> {
        let finished = removal.finish(self, result).await;
        self.publish_projects().await;
        finished
    }
    /// Under the exclusive boundary and catalog guard.
    async fn rename_worktree_inner(
        &self,
        project: &str,
        id: &str,
        name: String,
    ) -> Result<Worktree> {
        let cfg = self.config().await;
        let p = cfg
            .project(project)
            .ok_or_else(|| anyhow!("no project {project}"))?;
        let store = self.worktree_records();
        let index = store
            .worktrees
            .iter()
            .position(|w| w.id == id && w.project_id == p.id)
            .ok_or_else(|| anyhow!("no worktree {id}"))?;
        let old = store
            .worktrees
            .get(index)
            .ok_or_else(|| anyhow!("no worktree {id}"))?
            .clone();
        if !old.managed || old.phase != WorktreePhase::Ready {
            bail!("only ready managed worktrees can be renamed");
        }
        let users = self.app.sessions.worktree_attachments(&old).await;
        if !users.is_empty() {
            bail!(
                "Worktree remains attached to {}. Remove or move these sessions first.",
                users.join(", ")
            );
        }
        self.ensure_idle(&old).await?;
        let old_path = Path::new(&old.path);
        if old_path.file_name().and_then(|s| s.to_str()) != Some(&old.name) {
            bail!("worktree path does not match its recorded name");
        }
        let project_dir = old_path.parent().context("worktree root")?.to_path_buf();
        tokio::fs::create_dir_all(&project_dir).await?;
        let destination = checked_worktree_destination(&project_dir, &name).await?;
        let mut updated = old.clone();
        updated.name = name;
        updated.path = destination.to_string_lossy().into_owned();
        if old.path != updated.path {
            // A `Removing` record keeps Git's registration of its path after its files
            // are gone, so the disk check alone could move a sibling onto it.
            if store.worktrees.iter().any(|w| w.path == updated.path)
                || tokio::fs::symlink_metadata(&destination).await.is_ok()
            {
                bail!("destination {} already exists", destination.display());
            }
            let mut relocations = crate::worktrees::relocation::Relocations::new(
                store,
                vec![(index, updated.clone())],
            )?;
            let moved = relocations.execute(&self.app.workspace.configuration).await;
            self.publish_projects().await;
            moved?;
        }
        Ok(updated)
    }
    /// Git reads with no guard held; recording rechecks everything that can change meanwhile.
    async fn inspect_worktree(&self, q: &WorktreeRequest) -> Result<PreparedWorktree> {
        let project = self
            .config()
            .await
            .project(&q.project)
            .cloned()
            .ok_or_else(|| anyhow!("no project {}", q.project))?;
        let root = PathBuf::from(expand(&project.dir)).canonicalize()?;
        let repository = git(
            &root,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )
        .await?;
        let id = self.app.sessions.allocate_worktree_identity().await?;
        let managed = q.path.is_empty();
        let name = if !q.name.is_empty() {
            q.name.clone()
        } else if managed && !q.base_name.is_empty() {
            self.free_worktree_name(&root, &project, &q.base_name)
                .await?
        } else {
            id.get(..8).unwrap_or(&id).to_string()
        };
        crate::worktrees::check_name(&name)?;
        if managed {
            crate::worktrees::validate_new_branch(&root, &name).await?;
        }
        let branch = name.clone();
        let requested_path = if managed {
            let parent = crate::worktrees::project_root(&project);
            if !parent.is_absolute() {
                bail!("worktree root must be absolute");
            }
            parent.join(&name)
        } else {
            PathBuf::from(expand(&q.path)).canonicalize()?
        };
        if let Some(why) = crate::sandbox::refused(&requested_path.to_string_lossy()) {
            bail!("worktree reaches {why}");
        }
        if !managed {
            validate_external_worktree(&root, &repository, &requested_path).await?;
        }
        let base = if managed {
            crate::worktrees::inspection::resolve_commit(&root, &q.base).await?
        } else {
            // Registration preserves the existing checkout. Recovery must compare
            // against its HEAD, independent of the main checkout or requested base.
            crate::worktrees::inspection::resolve_commit(&requested_path, "").await?
        };
        let path = requested_path;
        Ok(PreparedWorktree {
            root,
            project: project.clone(),
            branch: branch.clone(),
            base: base.clone(),
            worktree: Worktree {
                id,
                project_id: project.id,
                name,
                path: path.to_string_lossy().into_owned(),
                repository,
                managed,
                initial_branch: if managed { branch } else { String::new() },
                base,
                phase: WorktreePhase::Allocating,
                error: String::new(),
                relocation: None,
                landed: None,
            },
            actor: q.actor.clone(),
        })
    }

    /// `base`, or the first of `base-2`, `base-3` that no worktree, local branch or file has.
    /// Nothing holds the name until it is recorded: of two creations racing for it, recording
    /// refuses the second.
    async fn free_worktree_name(
        &self,
        root: &Path,
        project: &ProjectCfg,
        base: &str,
    ) -> Result<String> {
        // Numbered, a reserved base (`main`) is a valid name; any other fault is the base's own.
        crate::worktrees::check_name(&format!("{base}-2"))?;
        let branches = git(
            root,
            &["for-each-ref", "--format=%(refname:strip=2)", "refs/heads"],
        )
        .await?;
        // A branch `NAME/x` also keeps Git from creating `NAME`.
        let mut taken: std::collections::HashSet<String> = branches
            .lines()
            .map(|branch| branch.split('/').next().unwrap_or(branch).to_owned())
            .collect();
        taken.extend(
            self.worktree_records()
                .worktrees
                .iter()
                .filter(|worktree| worktree.project_id == project.id)
                .map(|worktree| worktree.name.clone()),
        );
        let parent = crate::worktrees::project_root(project);
        let mut name = base.to_owned();
        let mut number = 1;
        while taken.contains(&name)
            || crate::worktrees::check_name(&name).is_err()
            || tokio::fs::symlink_metadata(parent.join(&name))
                .await
                .is_ok()
        {
            number += 1;
            name = format!("{base}-{number}");
        }
        Ok(name)
    }

    /// Under the catalog guard: the `Allocating` record claims the identity and path, and
    /// keeps other worktree operations off the checkout while Git runs unguarded.
    async fn record_allocation(&self, prepared: &mut PreparedWorktree) -> Result<()> {
        let worktree = &mut prepared.worktree;
        let cfg = self.config().await;
        // Git ran in the project's directory as inspected. An edit since then, allowed until
        // the project has a record, would file this checkout under another repository.
        let inspected = &prepared.project;
        let same_place = |p: &ProjectCfg| {
            expand(&p.dir) == expand(&inspected.dir)
                && crate::worktrees::project_root(p) == crate::worktrees::project_root(inspected)
        };
        if !cfg
            .projects
            .iter()
            .any(|p| p.id == worktree.project_id && same_place(p))
        {
            bail!(
                "Project {} changed while its worktree was being created. Try again.",
                inspected.name
            );
        }
        let mut directories = CreatedDirectories::default();
        let mut store = self.worktree_records();
        let registered = |store: &Store, w: &Worktree| {
            store
                .worktrees
                .iter()
                .any(|registered| registered.path == w.path || registered.id == w.id)
        };
        if registered(&store, worktree) {
            bail!("checkout already registered");
        }
        if worktree.managed {
            let path = create_managed_worktree_path(
                PathBuf::from(&worktree.path),
                &worktree.name,
                &mut directories,
            )
            .await?;
            worktree.path = path.to_string_lossy().into_owned();
            if registered(&store, worktree) {
                bail!("checkout already registered");
            }
        }
        store.worktrees.push(worktree.clone());
        self.app
            .workspace
            .configuration
            .save_worktrees(&store)
            .await?;
        // The allocating record now owns crash recovery for this directory.
        directories.commit();
        Ok(())
    }

    /// Under the catalog guard: only this creation changes its `Allocating` record.
    async fn publish_allocation(
        &self,
        mut worktree: Worktree,
        result: Result<()>,
        actor: Actor,
    ) -> Result<Worktree> {
        worktree.phase = if result.is_ok() {
            WorktreePhase::Ready
        } else {
            WorktreePhase::Error
        };
        worktree.error = result
            .err()
            .map(|error| format!("{error:#}"))
            .unwrap_or_default();
        let mut store = self.worktree_records();
        let record = store
            .worktrees
            .iter_mut()
            .find(|w| w.id == worktree.id && w.phase == WorktreePhase::Allocating)
            .ok_or_else(|| anyhow!("created worktree disappeared before publication"))?;
        *record = worktree.clone();
        self.app
            .workspace
            .configuration
            .save_worktrees(&store)
            .await?;
        self.publish_projects().await;
        if worktree.phase == WorktreePhase::Ready {
            let created = EventKind::WorktreeCreated {
                worktree: worktree.id.clone(),
                name: worktree.name.clone(),
            };
            self.record_event(&worktree, actor, created).await;
        }
        if !worktree.error.is_empty() {
            bail!(
                "worktree {} retained after allocation failure: {}",
                worktree.id,
                worktree.error
            );
        }
        Ok(worktree)
    }
    /// `selector` is a worktree ID or, when no ID matches, the one worktree with that name.
    async fn prepare_worktree_removal(
        &self,
        project: &str,
        selector: &str,
        options: RemovalOptions,
        actor: Actor,
    ) -> Result<WorktreeRemoval> {
        let cfg = self.config().await;
        let project = cfg
            .project(project)
            .ok_or_else(|| anyhow!("no project {project}"))?
            .clone();
        let store = self.worktree_records();
        let id = crate::worktrees::resolution::selected_id(&store, &project, selector)?;
        let id = id.as_str();
        let index = store
            .worktrees
            .iter()
            .position(|w| w.id == id && w.project_id == project.id && !project.id.is_empty())
            .ok_or_else(|| anyhow!("no removable worktree {id}"))?;
        let worktree = store
            .worktrees
            .get(index)
            .ok_or_else(|| anyhow!("no removable worktree {id}"))?
            .clone();
        if worktree.phase == WorktreePhase::Allocating {
            bail!("Worktree {id} is still being created.");
        }
        if worktree.phase == WorktreePhase::Removing {
            bail!("Worktree {id} is already being removed.");
        }
        // Startup recovery settles every relocation with a single surviving tree; one
        // still pending has both trees or neither, and only the user can tell which to
        // keep. A forced removal forgets the record and touches neither tree nor Git.
        if worktree.phase == WorktreePhase::Relocating && (!options.force || options.delete_branch)
        {
            bail!(
                "{} Otherwise force the removal (without deleting the branch): it forgets this record and keeps both directories and the Git registration.",
                worktree.error
            );
        }
        let users = self.app.sessions.worktree_attachments(&worktree).await;
        if !users.is_empty() {
            bail!(
                "Worktree remains attached to {}. Remove or move these sessions first.",
                users.join(", ")
            );
        }
        Ok(WorktreeRemoval {
            project,
            worktree,
            store,
            index,
            actor,
        })
    }

    /// Under the catalog guard.
    async fn recover_worktrees_inner(&self) -> Result<()> {
        let mut store = self.worktree_records();
        let mut changed = false;
        for w in &mut store.worktrees {
            if w.phase == WorktreePhase::Relocating {
                match crate::worktrees::relocation::recover(w).await {
                    Ok(settled) => changed |= settled,
                    Err(error) => {
                        tracing::warn!(worktree = %w.id, "relocation recovery failed: {error:#}");
                    }
                }
                continue;
            }
            if !matches!(w.phase, WorktreePhase::Allocating | WorktreePhase::Removing) {
                continue;
            }
            changed = true;
            let complete = if w.phase == WorktreePhase::Allocating && Path::new(&w.path).is_dir() {
                crate::worktrees::resolution::completed_allocation(&*self.config().await, w)
                    .await
                    .unwrap_or(false)
            } else {
                false
            };
            if complete {
                w.phase = WorktreePhase::Ready;
                w.error.clear();
            } else {
                w.error = format!(
                    "Operation {} was interrupted. Inspect the checkout or try manual removal.",
                    w.phase
                );
                w.phase = WorktreePhase::Error;
            }
        }
        if changed {
            self.app
                .workspace
                .configuration
                .save_worktrees(&store)
                .await?;
        }
        Ok(())
    }
}
/// The selected record and the catalog it was read from. `index` is valid only under the
/// catalog guard that read `store`; `finish` rereads both, because other worktrees may
/// change while the checkout is deleted with no guard held.
struct WorktreeRemoval {
    project: ProjectCfg,
    worktree: Worktree,
    store: Store,
    index: usize,
    /// Who asked; `worktree.removed` records it.
    actor: Actor,
}

impl WorktreeRemoval {
    fn record_mut(&mut self) -> Result<&mut Worktree> {
        self.store
            .worktrees
            .get_mut(self.index)
            .ok_or_else(|| anyhow!("no removable worktree {}", self.worktree.id))
    }

    async fn forget(mut self, manager: &Worktrees) -> Result<()> {
        self.store.worktrees.remove(self.index);
        manager
            .app
            .workspace
            .configuration
            .save_worktrees(&self.store)
            .await?;
        manager.record_removed(&self.worktree, self.actor).await;
        Ok(())
    }

    async fn record_intent(&mut self, manager: &Worktrees) -> Result<()> {
        self.record_mut()?.phase = WorktreePhase::Removing;
        manager
            .app
            .workspace
            .configuration
            .save_worktrees(&self.store)
            .await
    }

    async fn finish(mut self, manager: &Worktrees, result: Result<()>) -> Result<()> {
        // Only this removal changes a `Removing` record: other operations refuse it.
        self.store = manager.worktree_records();
        self.index = self
            .store
            .worktrees
            .iter()
            .position(|w| w.id == self.worktree.id && w.phase == WorktreePhase::Removing)
            .ok_or_else(|| {
                anyhow!(
                    "worktree {} record changed during its removal",
                    self.worktree.id
                )
            })?;
        match result {
            Ok(()) => {
                self.store.worktrees.remove(self.index);
                manager
                    .app
                    .workspace
                    .configuration
                    .save_worktrees(&self.store)
                    .await?;
                manager.record_removed(&self.worktree, self.actor).await;
                Ok(())
            }
            Err(error) => {
                // A failed deletion remains inspectable and retryable. Deletion moves the
                // checkout aside first, so a checkout still present was never touched.
                // A failed catalog save after deletion instead leaves the durable removing
                // intent for recovery.
                let phase = if Path::new(&self.worktree.path).is_dir() {
                    WorktreePhase::Ready
                } else {
                    WorktreePhase::Error
                };
                let record = self.record_mut()?;
                record.phase = phase;
                record.error = format!("{error:#}");
                manager
                    .app
                    .workspace
                    .configuration
                    .save_worktrees(&self.store)
                    .await?;
                Err(error)
            }
        }
    }
}

#[derive(Clone)]
pub(crate) struct Worktrees {
    app: super::Application,
}

impl Worktrees {
    fn configuration(&self) -> super::Configuration {
        super::Configuration::new(&self.app)
    }

    async fn config(&self) -> std::sync::Arc<Config> {
        self.configuration().config().await
    }

    fn worktree_records(&self) -> Store {
        self.app.workspace.configuration.records.worktrees()
    }

    /// Appends a worktree event once its record is saved, attributed to the actor the
    /// request carried from its admission (the daemon for its own work), under the same
    /// catalog guard as the save.
    async fn record_event(&self, worktree: &Worktree, actor: Actor, kind: EventKind) {
        self.app
            .services
            .flow_events
            .workspace
            .record_async(super::flow_events::event(
                worktree.project_id.clone(),
                actor,
                kind,
            ))
            .await;
    }

    async fn record_removed(&self, worktree: &Worktree, actor: Actor) {
        let removed = EventKind::WorktreeRemoved {
            worktree: worktree.id.clone(),
            name: worktree.name.clone(),
        };
        self.record_event(worktree, actor, removed).await;
    }

    pub(crate) fn new(application: &super::Application) -> Self {
        Self {
            app: application.clone(),
        }
    }

    /// The `projects` push carries the checkouts, so clients read nothing after it.
    async fn publish_projects(&self) {
        crate::application::projects::publish(&self.app).await;
    }

    pub(crate) async fn rename_worktree(
        &self,
        project: String,
        id: String,
        name: String,
    ) -> Result<Worktree> {
        crate::worktrees::check_name(&name)?;
        let manager = self.clone();
        self.app
            .sessions
            .owned_session_operation(Box::pin(async move {
                let _lock = manager.app.workspace.worktrees.mutation.lock().await;
                manager.rename_worktree_inner(&project, &id, name).await
            }))
            .await
    }

    /// Under the exclusive boundary and catalog guard, before a worktree moves: refuses one
    /// whose path a land, a rebase or a check uses while it runs with neither guard held.
    pub(crate) async fn ensure_idle(&self, worktree: &Worktree) -> Result<()> {
        if self.app.workspace.worktrees.is_occupied(&worktree.id) {
            bail!(
                "Worktree {} is being landed or rebased. Try again when that ends.",
                worktree.name
            );
        }
        let running = super::checks::Checks::new(&self.app)
            .unfinished(worktree)
            .await;
        if !running.is_empty() {
            bail!(
                "Worktree {} has queued or running checks: {}. Wait for them or cancel them first.",
                worktree.name,
                running.join(", ")
            );
        }
        Ok(())
    }

    pub(crate) async fn worktree_base(
        &self,
        caller: &str,
        project: &str,
        revision: &str,
    ) -> Result<String> {
        let checkout = self
            .worktree_base_checkout(caller, project, revision)
            .await?;
        crate::worktrees::inspection::resolve_commit(&checkout, revision).await
    }

    /// The checkout whose revision a new worktree starts from; resolving it is separate Git I/O.
    pub(crate) async fn worktree_base_checkout(
        &self,
        caller: &str,
        project: &str,
        revision: &str,
    ) -> Result<PathBuf> {
        let cfg = self.configuration().config().await;
        let project = cfg
            .project(project)
            .ok_or_else(|| anyhow!("unknown project"))?;
        let selected = if revision.is_empty() && caller != crate::tasks::HOST {
            // The caller's checkout is a base only for its own project.
            match self.app.sessions.session_cfg(caller).await {
                Some(session) if session.project == project.name => session.worktree,
                _ => String::new(),
            }
        } else {
            String::new()
        };
        let project = self
            .app
            .sessions
            .resolve_worktree(project, &selected)
            .await?;
        Ok(PathBuf::from(expand(&project.dir)))
    }

    pub(crate) async fn create_worktree(&self, q: WorktreeRequest) -> Result<Worktree> {
        self.create_admitted_worktree(q, || async { Ok(()) }).await
    }

    /// Inspect and allocate with no session boundary; record and publish briefly under the
    /// shared boundary and catalog guard. `admit` rechecks the requester before recording.
    /// Owned: once recorded, cancellation cannot strand an `Allocating` record.
    pub(crate) async fn create_admitted_worktree<A, F>(
        &self,
        q: WorktreeRequest,
        admit: A,
    ) -> Result<Worktree>
    where
        A: Fn() -> F + Send + Sync + 'static,
        F: std::future::Future<Output = Result<()>> + Send,
    {
        self.configuration().reload_if_changed().await;
        let manager = self.clone();
        Box::pin(self.app.sessions.owned_staged_operation(async move {
            #[cfg(test)]
            crate::test_support::pause_at(&manager.app.sessions.worktree_inspection_pause).await;
            let mut prepared = manager.inspect_worktree(&q).await?;
            manager
                .app
                .sessions
                .session_read_operation(async {
                    admit().await?;
                    let _lock = manager.app.workspace.worktrees.mutation.lock().await;
                    manager.record_allocation(&mut prepared).await
                })
                .await?;
            #[cfg(test)]
            crate::test_support::pause_at(&manager.app.sessions.worktree_allocation_pause).await;
            let PreparedWorktree {
                root,
                project,
                branch,
                base,
                worktree,
                actor,
            } = prepared;
            let path = Path::new(&worktree.path);
            let result = if worktree.managed {
                crate::worktrees::allocate(&root, path, &branch, &base).await
            } else {
                Ok(())
            }
            .and_then(|()| crate::sandbox::cache::reconcile(&project, path));
            manager
                .app
                .sessions
                .session_read_operation(async {
                    let _lock = manager.app.workspace.worktrees.mutation.lock().await;
                    manager.publish_allocation(worktree, result, actor).await
                })
                .await
        }))
        .await
    }

    /// Remove by ID for `actor`, keeping branches and external checkout files.
    pub(crate) async fn remove_worktree(
        &self,
        project: String,
        id: String,
        actor: Actor,
    ) -> Result<()> {
        self.remove_selected_worktree(project, id, RemovalOptions::default(), actor, || async {
            Ok(())
        })
        .await
    }

    /// Removes a checkout its creator gives up. The project comes from the record, since it may
    /// have been renamed after the checkout was created.
    pub(crate) async fn remove_new(&self, id: String, actor: Actor) -> Result<()> {
        let project_id = self
            .worktree_records()
            .worktrees
            .into_iter()
            .find(|worktree| worktree.id == id)
            .ok_or_else(|| anyhow!("no worktree {id}"))?
            .project_id;
        let config = self.config().await;
        let project = config
            .projects
            .iter()
            .find(|project| project.id == project_id)
            .context("the worktree's project no longer exists")?;
        self.remove_worktree(project.name.clone(), id, actor).await
    }

    /// `selector` is an ID or a name unique in the project; `options` widen what is deleted.
    /// Mirrors creation: claim the record under the exclusive boundary, run Git checks
    /// and the recursive delete with no session boundary, then retire the record briefly
    /// under the shared boundary. `admit` rechecks the requester before the claim.
    /// Owned: once claimed, cancellation cannot strand a `Removing` record.
    pub(crate) async fn remove_selected_worktree<A, F>(
        &self,
        project: String,
        selector: String,
        options: RemovalOptions,
        actor: Actor,
        admit: A,
    ) -> Result<()>
    where
        A: Fn() -> F + Send + Sync + 'static,
        F: std::future::Future<Output = Result<()>> + Send,
    {
        self.remove_claimed(project, selector, options, actor, admit, None)
            .await
            .1
    }

    /// Land's removal: with the branch, after deleting the ignored files, which a removal
    /// refuses. The claim comes first, so no session can start among files being deleted.
    /// The sweep is `None` when the claim was refused; a failed one restores the record.
    pub(crate) async fn sweep_and_remove<A, F>(
        &self,
        project: String,
        id: String,
        actor: Actor,
        admit: A,
    ) -> (Option<Swept>, Result<()>)
    where
        A: Fn() -> F + Send + Sync + 'static,
        F: std::future::Future<Output = Result<()>> + Send,
    {
        let options = RemovalOptions {
            delete_branch: true,
            ..RemovalOptions::default()
        };
        self.remove_claimed(project, id, options, actor, admit, Some(GitLog::default()))
            .await
    }

    /// The stages of both removals; `sweep` deletes the ignored files, recording its Git
    /// calls there.
    async fn remove_claimed<A, F>(
        &self,
        project: String,
        selector: String,
        options: RemovalOptions,
        actor: Actor,
        admit: A,
        sweep: Option<GitLog>,
    ) -> (Option<Swept>, Result<()>)
    where
        A: Fn() -> F + Send + Sync + 'static,
        F: std::future::Future<Output = Result<()>> + Send,
    {
        self.configuration().reload_if_changed().await;
        let manager = self.clone();
        Box::pin(self.app.sessions.owned_staged_operation(async move {
            // Exclusive: attachment checks must not race a session start in the checkout.
            let removal = manager
                .app
                .sessions
                .session_operation(async {
                    admit().await?;
                    let _lock = manager.app.workspace.worktrees.mutation.lock().await;
                    manager
                        .claim_removal(&project, &selector, options, actor)
                        .await
                })
                .await;
            let removal = match removal {
                Ok(Some(removal)) => removal,
                Ok(None) => return (None, Ok(())),
                Err(error) => return (None, Err(error)),
            };
            #[cfg(test)]
            crate::test_support::pause_at(&manager.app.sessions.worktree_removal_pause).await;
            let (swept, result) = match sweep {
                None => (None, Ok(())),
                Some(mut log) => {
                    let result = sweep_ignored(&mut log, Path::new(&removal.worktree.path)).await;
                    let swept = Swept {
                        calls: log.take(),
                        done: result.is_ok(),
                    };
                    (Some(swept), result)
                }
            };
            let result = match result {
                Ok(()) => {
                    remove_worktree_checkout(
                        &removal.project,
                        &removal.worktree,
                        options,
                        &manager.app.workspace.worktrees.branch_deletion,
                    )
                    .await
                }
                Err(error) => Err(error),
            };
            let removed = manager
                .app
                .sessions
                .session_read_operation(async {
                    let _lock = manager.app.workspace.worktrees.mutation.lock().await;
                    manager.publish_removal(removal, result).await
                })
                .await;
            (swept, removed)
        }))
        .await
    }

    /// Rebases a worktree's branch onto `onto` for `actor` (SW-693, a flow's `wt.rebase`).
    /// `project` is the project ID, `selector` the worktree's ID or name. Git runs with
    /// neither guard held, under the landing mutex so it never interleaves with a land;
    /// owned, so a dropped caller cannot stop it between a conflict and its abort.
    /// Appends `worktree.rebased` when the branch moved. Refusals are outcomes
    /// (`ok: false`); errors mean the record or Git could not be reached.
    pub(crate) async fn rebase_worktree(
        &self,
        project: String,
        selector: String,
        onto: String,
        actor: Actor,
    ) -> Result<crate::worktrees::rebase::Rebased> {
        let manager = self.clone();
        Box::pin(self.app.sessions.owned_staged_operation(async move {
            let state = &manager.app.workspace.worktrees;
            let _landing = state.landing.lock().await;
            let (worktree, _occupied) = {
                let _mutation = state.mutation.lock().await;
                let worktree = manager.rebase_target(&project, &selector).await?;
                let occupied = state.occupy(&worktree.id);
                (worktree, occupied)
            };
            #[cfg(test)]
            crate::test_support::pause_at(&manager.app.sessions.worktree_rebase_pause).await;
            let mut log = GitLog::default();
            let rebased =
                crate::worktrees::rebase::rebase(&mut log, Path::new(&worktree.path), &onto)
                    .await?;
            if rebased.ok && rebased.moved {
                let event = EventKind::WorktreeRebased {
                    worktree: worktree.id.clone(),
                    onto,
                    head: rebased.head.clone(),
                };
                manager.record_event(&worktree, actor, event).await;
            }
            Ok(rebased)
        }))
        .await
    }

    /// The ready worktree record a rebase acts on; never the main checkout.
    async fn rebase_target(&self, project: &str, selector: &str) -> Result<Worktree> {
        let config = self.configuration().config().await;
        let project = config
            .projects
            .iter()
            .find(|p| p.id == project && !project.is_empty())
            .ok_or_else(|| anyhow!("no project {project}"))?
            .clone();
        drop(config);
        let store = self.worktree_records();
        let id = crate::worktrees::resolution::selected_id(&store, &project, selector)?;
        if id == "main" || id.is_empty() {
            bail!("the main checkout is what worktrees rebase onto; name a worktree");
        }
        let worktree = store
            .worktrees
            .into_iter()
            .find(|w| w.id == id && w.project_id == project.id)
            .ok_or_else(|| anyhow!("no worktree {selector} in project {}", project.name))?;
        if worktree.phase != WorktreePhase::Ready {
            bail!("worktree {} is not ready", worktree.name);
        }
        Ok(worktree)
    }

    pub(crate) async fn recover_worktrees(&self) -> Result<()> {
        let _mutation = self.app.workspace.worktrees.mutation.lock().await;
        self.recover_worktrees_inner().await
    }
}

#[cfg(test)]
#[path = "worktrees_tests.rs"]
mod tests;
