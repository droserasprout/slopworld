//! Worker policy and checkout/task/session orchestration, including cancellation rollback
//! and admission under the running-worker cap (`worker_queue.rs` holds the waiting spawns).
//! Session owns caller facts, identity reservation, registration and lifecycle guards.
use super::worker_queue::{QueuedAccess, QueuedKey, QueuedStart};
use super::worktrees::WorktreeRequest;
use crate::agent_templates::AgentTemplate;
use crate::application::worktrees::Worktrees;
use crate::config::transactions::ConfigMutation;
use crate::config::{Config, NetworkMode, ProjectScope, SessionCfg};
use crate::session::SessionRuntime;
use anyhow::{Context, Result, anyhow, bail};
use std::sync::Arc;

/// A new worker's first message. `task accept` prints the task, how to report on it and
/// where the briefing is, so apps without session-start hooks need nothing else.
const WORKER_PROMPT: &str =
    "You are a SlopWorld worker. Run `slopctl task accept` and follow what it prints.";

#[derive(Debug, Clone)]
pub struct WorkerSpawn {
    pub task: crate::tasks::Task,
    pub session: String,
    /// Set when the worker waits for a slot: queued spawns that start before it.
    pub queued_ahead: Option<usize>,
}

struct WorkerCommitContext {
    config: std::sync::Arc<Config>,
    prompt: Option<String>,
}

/// The first stage's outcome; holding it keeps the worker name reserved.
struct SpawnPlan {
    request: WorkerRequest,
    name: crate::session::WorkerName,
    session: SessionCfg,
    caller: String,
    body: String,
    durable: bool,
    checkout: Option<NewCheckout>,
    context: WorkerCommitContext,
}

/// A new checkout to allocate outside the exclusive boundary.
struct NewCheckout {
    checkout: std::path::PathBuf,
    revision: String,
    request: WorktreeRequest,
}

/// Checkout selection is exclusive by construction; HTTP decodes its request flags.
#[derive(Clone)]
pub(crate) enum WorkerCheckout {
    Existing(String),
    New { base: String, name: String },
}

#[derive(Clone)]
pub(crate) struct WorkerRequest {
    pub name: String,
    pub caller: String,
    pub project: String,
    pub template: String,
    pub body: String,
    pub durable: bool,
    pub checkout: WorkerCheckout,
    /// The worker task's declared result and held gate.
    pub options: crate::tasks::TaskOptions,
    /// Set when a flow run spawns: `caller` is then the run's label.
    pub run: Option<RunCaller>,
}

/// A flow run spawning a worker (SW-693). A run is no session: it acts in its own project
/// with its grant's permissions, captured by the engine, and any template, and the worker
/// records the run's label (`flow:NAME#RUN`) as its parent and parent identity. A queued
/// spawn reads the grant again at dispatch ([`RunCaller::current`]).
#[derive(Clone, Debug)]
pub(crate) struct RunCaller {
    pub label: String,
    /// The project's name, as sessions name it.
    pub project: String,
    /// The project's ID and the flow's name.
    pub project_id: String,
    pub flow: String,
    /// The limits the run pinned: a queued spawn's grant is read within these, as the run's
    /// own steps read it.
    pub limits: Option<crate::flows::api::decl::LimitsSpec>,
    pub permissions: crate::config::AgentPermissions,
}

/// A queued run spawn's grant could not be read now (its flow's check found no free child,
/// or the read failed): no verdict, so the spawn stays queued and is tried again, as the
/// run's own step is.
#[derive(Debug)]
struct GrantUnavailable(String);

impl std::fmt::Display for GrantUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "reading the flow's grant: {}", self.0)
    }
}

impl std::error::Error for GrantUnavailable {}

impl RunCaller {
    /// The run as it may spawn now, from one read of the run's grant, as the run's next
    /// step reads it: within its pinned limits. A run without pinned limits, or a flow that is
    /// gone, refuses; a grant that cannot be read now is
    /// [`GrantUnavailable`].
    async fn current(&self, app: &super::Application) -> Result<Self> {
        let Some(limits) = &self.limits else {
            bail!("{}", crate::flows::engine::host::Gone::Unpinned.message());
        };
        let grant = super::flows::Flows::new(app)
            .run_grant(crate::flows::engine::host::RunGrant {
                project: &self.project_id,
                flow: &self.flow,
                limits,
            })
            .await
            .map_err(|error| GrantUnavailable(format!("{error:#}")))?
            .map_err(|gone| anyhow!("{}", gone.message()))?;
        Ok(Self {
            permissions: grant.permissions,
            ..self.clone()
        })
    }

    /// The name a worker of this run gets, numbered when taken: the one the flow gives, else the
    /// flow and the template. A flow runs again and again, so an exact name would fail
    /// whenever an earlier run's worker still has it.
    pub(crate) fn worker_base_name(&self, requested: &str, template: &str) -> String {
        if requested.is_empty() {
            crate::session::name_slug(&format!("{}-{}", self.flow, template.trim()), "flow")
        } else {
            requested.to_owned()
        }
    }

    /// The run as a spawning agent: the same project, template and access checks.
    fn caller(&self) -> Caller {
        Caller::Agent {
            project: self.project.clone(),
            identity: self.label.clone(),
            policy: crate::flows::access::run_workers(),
            permissions: self.permissions.clone(),
        }
    }
}

/// Runtime facts captured by the session owner under its operation boundary.
pub(crate) enum Caller {
    Root,
    Agent {
        project: String,
        identity: String,
        policy: crate::config::WorkerPolicy,
        permissions: crate::config::AgentPermissions,
    },
    HostTerminal,
    Missing,
}

pub(crate) struct PreparedWorker {
    pub name: String,
    pub session: SessionCfg,
    pub caller: String,
    pub body: String,
    pub durable: bool,
    pub checkout: WorkerCheckout,
}

/// The project a request names, blank for the caller's own. An agent's `scope` decides whether
/// it may name another; whether the action itself is allowed there is the caller's to check.
pub(crate) fn project(
    cfg: &Config,
    caller: &str,
    context: &Caller,
    requested: &str,
    scope: ProjectScope,
) -> Result<String> {
    let requested = requested.trim();
    let caller_project = match context {
        Caller::Root => None,
        Caller::Missing => bail!("no such caller session: {caller}"),
        Caller::HostTerminal => {
            bail!("A host terminal cannot own a worker. Choose an agent caller.")
        }
        Caller::Agent { project, .. } => {
            let project = project.trim();
            if project.is_empty() && (requested.is_empty() || scope != ProjectScope::All) {
                bail!("caller {caller} has no project context");
            }
            Some(project)
        }
    };
    let project = if requested.is_empty() {
        caller_project.ok_or_else(|| anyhow!("a worker needs a project context"))?
    } else {
        requested
    };
    if cfg.project(project).is_none() {
        bail!("no such worker project: {project}");
    }
    if let Some(own) = caller_project
        && own != project
        && scope != ProjectScope::All
    {
        bail!("caller {caller} may act only in project {own}");
    }
    Ok(project.to_owned())
}

pub(crate) fn template(
    caller: &str,
    context: &Caller,
    project: &str,
    requested: &str,
    templates: &[AgentTemplate],
) -> Result<AgentTemplate> {
    if requested.is_empty() {
        bail!("a worker needs a template");
    }
    match context {
        Caller::Root => {}
        Caller::Missing => bail!("no such caller session: {caller}"),
        Caller::HostTerminal => {
            bail!("A host terminal cannot own a worker. Choose an agent caller.")
        }
        Caller::Agent {
            project: own,
            policy,
            ..
        } => {
            if own.trim() != project {
                bail!("Caller {caller} cannot use project {project}.");
            }
            if !policy.allows(requested) {
                bail!("This agent cannot spawn workers from template {requested}.");
            }
        }
    }
    templates
        .iter()
        .find(|template| template.name == requested)
        .cloned()
        .ok_or_else(|| anyhow!("no such agent template: {requested}"))
}

/// Limit a worker's own access to what its parent agent may hand down now.
fn cap_by_parent(
    session: &mut SessionCfg,
    permissions: &crate::config::AgentPermissions,
    policy: &crate::config::WorkerPolicy,
    project: &str,
) {
    session.permissions = std::mem::take(&mut session.permissions).intersect(permissions, project);
    session.workers.enabled &= policy.recursive;
    session.workers.recursive &= policy.recursive;
    if !policy.all_templates {
        session.workers.templates = if session.workers.all_templates {
            policy.templates.clone()
        } else {
            session
                .workers
                .templates
                .intersection(&policy.templates)
                .cloned()
                .collect()
        };
        session.workers.all_templates = false;
    }
}

/// The access a queued worker starts with. `fresh` is what a spawn gets now from the
/// template and the parent. Each setting the worker editor changed during the wait (it
/// differs from the queued `granted` access) keeps the saved value, capped by `fresh`, so
/// an edit can only narrow current policy; every other setting takes `fresh`.
fn keep_queued_edits(
    granted: &QueuedAccess,
    saved: &SessionCfg,
    mut fresh: SessionCfg,
    project: &str,
) -> SessionCfg {
    fn pick<T: PartialEq + Clone>(saved: &T, granted: &T, fresh: &T) -> T {
        (if saved == granted { fresh } else { saved }).clone()
    }
    let crate::config::AgentPermissions {
        followup,
        cancel,
        terminal,
        lifecycle,
        delete,
        board_access,
        own_project_board: _,
        visible_boards: _,
        worktrees,
        land,
        flows,
    } = &saved.permissions;
    let (g, f) = (&granted.permissions, &fresh.permissions);
    // Seeing the worker's own project board is one setting with two routes, the dynamic
    // checkbox and an explicit grant, and the parent may switch routes during the wait.
    // Merge it apart from the other boards so an edit to it survives the switch.
    let sees_own =
        |access: &crate::config::AgentPermissions| access.sees_board(project, Some(project));
    let other_boards = |access: &crate::config::AgentPermissions| {
        let mut boards = access.visible_boards.clone();
        boards.remove(project);
        boards
    };
    let edited = crate::config::AgentPermissions {
        followup: pick(followup, &g.followup, &f.followup),
        cancel: pick(cancel, &g.cancel, &f.cancel),
        terminal: pick(terminal, &g.terminal, &f.terminal),
        lifecycle: pick(lifecycle, &g.lifecycle, &f.lifecycle),
        delete: pick(delete, &g.delete, &f.delete),
        board_access: pick(board_access, &g.board_access, &f.board_access),
        own_project_board: pick(&sees_own(&saved.permissions), &sees_own(g), &sees_own(f)),
        visible_boards: pick(
            &other_boards(&saved.permissions),
            &other_boards(g),
            &other_boards(f),
        ),
        worktrees: pick(worktrees, &g.worktrees, &f.worktrees),
        land: pick(land, &g.land, &f.land),
        flows: pick(flows, &g.flows, &f.flows),
    };
    fresh.permissions = edited.intersect(f, project);

    let crate::config::WorkerPolicy {
        enabled,
        templates,
        all_templates,
        recursive,
    } = &saved.workers;
    let g = &granted.workers;
    let f = &mut fresh.workers;
    let edited_enabled = pick(enabled, &g.enabled, &f.enabled);
    let edited_recursive = pick(recursive, &g.recursive, &f.recursive);
    f.enabled &= edited_enabled;
    f.recursive &= edited_recursive;
    // The template allowlist is one setting: the edited selection within the current one.
    let edited_allowlist = *all_templates != g.all_templates || *templates != g.templates;
    if edited_allowlist && !*all_templates {
        f.templates = if f.all_templates {
            templates.clone()
        } else {
            templates.intersection(&f.templates).cloned().collect()
        };
        f.all_templates = false;
    }
    fresh
}

pub(crate) fn prepare(
    cfg: &Config,
    context: &Caller,
    templates: &[AgentTemplate],
    request: WorkerRequest,
) -> Result<PreparedWorker> {
    let WorkerRequest {
        name: requested_name,
        caller,
        project: requested,
        template: name,
        body,
        durable,
        checkout,
        options: _,
        run: _,
    } = request;
    if body.trim().is_empty() {
        bail!("Worker task text cannot be empty.");
    }
    let requested_name = requested_name.trim().to_owned();
    if !requested_name.is_empty() {
        crate::session::check_name(&requested_name)?;
    }
    let caller = caller.trim().to_owned();
    if caller.is_empty() {
        bail!("a worker needs a caller identity");
    }
    // Spawning stays in the caller's project, whatever else it may reach.
    let project = project(cfg, &caller, context, &requested, ProjectScope::Project)?;
    let template = template(&caller, context, &project, name.trim(), templates)?;
    let mut session =
        worker_session_from_template(&template, "worker-validation".into(), &project, &caller);
    let p = cfg
        .project(&project)
        .ok_or_else(|| anyhow!("no such worker project: {project}"))?;
    if let Caller::Agent {
        identity,
        policy,
        permissions,
        ..
    } = context
    {
        session.parent_id.clone_from(identity);
        cap_by_parent(&mut session, permissions, policy, &p.id);
    } else {
        session.parent_id = crate::tasks::HOST.into();
        session.workers.enabled = false;
    }
    // Workers must reach the task API; their template supplies execution settings.
    if cfg.network_of(&session, p) == NetworkMode::None {
        bail!(
            "Worker template {} disables networking. Task API access requires a network.",
            template.name
        );
    }
    if cfg.command_of(&session).trim().is_empty() {
        bail!(
            "worker template {} does not resolve to an executable command",
            template.name
        );
    }
    // A shell cannot follow the task flow, and the worker prompt typed into it would run
    // its backticked slopctl commands against the task.
    if cfg.runs_shell(&session) {
        bail!(
            "Worker template {} runs a shell. Workers need an agent app.",
            template.name
        );
    }
    crate::runtime::validate_limits(&session.limits)?;
    Ok(PreparedWorker {
        name: requested_name,
        session,
        caller,
        body,
        durable,
        checkout,
    })
}

/// Create a session from the selected template with a new private identity and hierarchy metadata owned by the daemon.
/// Workers use the selected project's current mounts without inheriting caller settings.
/// Stop workers after their tasks exit. The operator must explicitly request a retry.
pub(crate) fn worker_session_from_template(
    template: &AgentTemplate,
    name: String,
    project: &str,
    owner_name: &str,
) -> SessionCfg {
    let mut session = template.instantiate(name, project.to_string());
    session.worker = true;
    session.initial_prompt.clear();
    session.parent = owner_name.to_string();
    session.task_id.clear();
    session.autostart = false;
    session.auto_resume = false;
    session.daemon_token = None;
    // Land is never inherited, not even from template defaults on a root spawn, so a
    // worker starts without it whether or not it waited in the queue.
    session.permissions.land = ProjectScope::Deny;
    session
}

/// A newly allocated checkout belongs to the request until worker startup commits it.
/// On cancellation, a detached cleanup task removes it unless a failed durable session
/// still references it. Existing checkouts never enter this guard.
pub(super) struct NewWorktree {
    worktrees: Worktrees,
    project: String,
    id: Option<String>,
    /// The spawner the checkout was created for; a rollback removes it in its name.
    actor: crate::flows::events::Actor,
}

impl NewWorktree {
    async fn allocate(
        manager: Arc<SessionRuntime>,
        worktrees: Worktrees,
        request: WorktreeRequest,
    ) -> anyhow::Result<(String, Self)> {
        // Keep allocation and its rollback owner together so cancellation drops the guard.
        manager
            .clone()
            .owned_staged_operation(Box::pin(async move {
                let (project, actor) = (request.project.clone(), request.actor.clone());
                let created = Box::pin(worktrees.create_worktree(request)).await?;
                Ok((
                    created.id.clone(),
                    Self {
                        worktrees,
                        project,
                        id: Some(created.id),
                        actor,
                    },
                ))
            }))
            .await
    }

    pub(super) async fn rollback(&mut self) {
        let Some(id) = self.id.take() else { return };
        if let Err(error) = self
            .worktrees
            .remove_worktree(self.project.clone(), id, self.actor.clone())
            .await
        {
            tracing::warn!("new worker worktree retained after failed startup: {error:#}");
        }
    }

    pub(super) fn keep(&mut self) {
        self.id = None;
    }
}

impl Drop for NewWorktree {
    fn drop(&mut self) {
        let Some(id) = self.id.take() else { return };
        let worktrees = self.worktrees.clone();
        let (project, actor) = (self.project.clone(), self.actor.clone());
        tokio::spawn(async move {
            if let Err(error) = worktrees.remove_worktree(project, id, actor).await {
                tracing::warn!("new worker worktree retained after cancellation: {error:#}");
            }
        });
    }
}

/// Worker spawns take the runtime boundary per stage; owned commit outlives requester cancellation.
#[derive(Clone)]
pub(crate) struct Workers {
    app: super::Application,
}

impl Workers {
    fn configuration(&self) -> super::Configuration {
        super::Configuration::new(&self.app)
    }

    pub(crate) fn new(application: &super::Application) -> Self {
        Self {
            app: application.clone(),
        }
    }

    #[cfg(test)]
    pub(crate) async fn spawn_worker(
        &self,
        caller: String,
        project: String,
        template: String,
        body: String,
        durable: bool,
    ) -> Result<WorkerSpawn> {
        self.create_worker(WorkerRequest {
            name: String::new(),
            caller,
            project,
            template,
            body,
            durable,
            checkout: WorkerCheckout::Existing(String::new()),
            options: crate::tasks::TaskOptions::default(),
            run: None,
        })
        .await
    }

    #[cfg(test)]
    pub(crate) async fn create_worker(&self, request: WorkerRequest) -> Result<WorkerSpawn> {
        self.spawn(request, None, || async { Ok(()) }).await
    }

    /// Plan under the exclusive boundary, allocate a new checkout outside it, then commit
    /// under it again. `admit` rechecks the requester each time the boundary is taken.
    pub(crate) async fn spawn<A, F>(
        &self,
        request: WorkerRequest,
        prompt: Option<String>,
        admit: A,
    ) -> Result<WorkerSpawn>
    where
        A: Fn() -> F,
        F: std::future::Future<Output = Result<()>>,
    {
        let plan = self
            .configuration()
            .session_request(async {
                admit().await?;
                self.plan(request, prompt).await
            })
            .await?;
        let (plan, mut allocated) = self.allocate(plan).await?;
        let manager = self.clone();
        self.configuration()
            .session_request(async {
                if let Err(error) = admit().await {
                    if let Some(owned) = &mut allocated {
                        owned.rollback().await;
                    }
                    return Err(error);
                }
                // Owned: a requester cancelled during commit must not remove a started worker's tree.
                self.app
                    .sessions
                    .owned_session_operation(Box::pin(async move {
                        let mut plan = plan;
                        let result = match manager.revalidate(&mut plan).await {
                            Ok(()) => manager.commit_worker(plan).await,
                            Err(error) => Err(error),
                        };
                        match result {
                            Ok((spawn, None)) => {
                                if let Some(owned) = &mut allocated {
                                    owned.keep();
                                }
                                Ok(spawn)
                            }
                            // The queued start owns the new checkout until it starts or is dropped.
                            Ok((spawn, Some(mut queued))) => {
                                queued.worktree = allocated.take();
                                manager.app.services.worker_queue.push_back(queued);
                                Ok(spawn)
                            }
                            Err(error) => {
                                if let Some(owned) = &mut allocated {
                                    owned.rollback().await;
                                }
                                Err(error)
                            }
                        }
                    }))
                    .await
            })
            .await
    }

    /// Validate the request, reserve the worker name and settle what the checkout needs.
    async fn plan(&self, request: WorkerRequest, prompt: Option<String>) -> Result<SpawnPlan> {
        let config = self.configuration().config().await;
        let context = self.caller(&request).await;
        // The spawner as captured with its context: the host, a run, or the agent by identity.
        let spawner = match (&context, &request.run) {
            (_, Some(run)) => crate::application::flow_events::actor(&run.label, None),
            (Caller::Agent { identity, .. }, None) => crate::flows::events::Actor::Agent {
                id: identity.clone(),
                name: request.caller.trim().to_owned(),
            },
            _ => crate::flows::events::Actor::Host,
        };
        let templates = self.app.services.templates.list().await;
        let PreparedWorker {
            name,
            mut session,
            caller,
            body,
            durable,
            checkout,
        } = prepare(&config, &context, &templates, request.clone())?;
        let p = config
            .project(&session.project)
            .context("prepared worker project disappeared")?;
        let checkout = match checkout {
            WorkerCheckout::Existing(selector) => {
                let id = crate::worktrees::resolution::selected_id(
                    &self.app.sessions.worktree_records(),
                    p,
                    &selector,
                )?;
                self.app.sessions.resolve_worktree(p, &id).await?;
                session.worktree = id;
                None
            }
            WorkerCheckout::New { base, name } => {
                let checkout = self
                    .worktrees()
                    .worktree_base_checkout(&caller, &session.project, &base)
                    .await?;
                Some(NewCheckout {
                    checkout,
                    revision: base,
                    request: WorktreeRequest {
                        project: session.project.clone(),
                        name,
                        actor: spawner,
                        ..WorktreeRequest::default()
                    },
                })
            }
        };
        let sessions = &self.app.sessions;
        let name = match &request.run {
            Some(run) => {
                sessions
                    .reserve_numbered_worker_name(&run.worker_base_name(&name, &request.template))
                    .await?
            }
            None => {
                sessions
                    .reserve_worker_name(&session.project, &caller, &name)
                    .await?
            }
        };
        Ok(SpawnPlan {
            request,
            name,
            session,
            caller,
            body,
            durable,
            checkout,
            context: WorkerCommitContext { config, prompt },
        })
    }

    /// Slow Git work runs without the exclusive boundary; the plan keeps the name reserved.
    async fn allocate(&self, mut plan: SpawnPlan) -> Result<(SpawnPlan, Option<NewWorktree>)> {
        let Some(NewCheckout {
            checkout,
            revision,
            mut request,
        }) = plan.checkout.take()
        else {
            return Ok((plan, None));
        };
        request.base = crate::worktrees::inspection::resolve_commit(&checkout, &revision).await?;
        let (id, owned) =
            NewWorktree::allocate(self.app.sessions.clone(), self.worktrees(), request).await?;
        plan.session.worktree = id;
        Ok((plan, Some(owned)))
    }

    /// The spawning caller's facts: a run's as captured, else the session's now.
    async fn caller(&self, request: &WorkerRequest) -> Caller {
        match &request.run {
            Some(run) => run.caller(),
            None => self.app.sessions.worker_caller(request.caller.trim()).await,
        }
    }

    /// The boundary was released: recheck policy, project and checkout against current state.
    async fn revalidate(&self, plan: &mut SpawnPlan) -> Result<()> {
        let config = self.configuration().config().await;
        let context = self.caller(&plan.request).await;
        let templates = self.app.services.templates.list().await;
        let current = prepare(&config, &context, &templates, plan.request.clone())?;
        anyhow::ensure!(
            current.session.project == plan.session.project,
            "Worker project changed."
        );
        let project = config
            .project(&plan.session.project)
            .context("Worker project disappeared.")?;
        self.app
            .sessions
            .resolve_worktree(project, &plan.session.worktree)
            .await?;
        plan.context.config = config;
        Ok(())
    }

    fn worktrees(&self) -> Worktrees {
        Worktrees::new(&self.app)
    }

    /// Persist the task before registering the session, then start it or, at the cap,
    /// return the queued start for the caller to enqueue with its checkout.
    async fn commit_worker(&self, plan: SpawnPlan) -> Result<(WorkerSpawn, Option<QueuedStart>)> {
        let SpawnPlan {
            request,
            name,
            mut session,
            caller,
            body,
            durable,
            checkout: _,
            context,
        } = plan;
        let sessions = &self.app.sessions;
        let _spawn = sessions.worker_registration_guard().await;
        sessions.claim_worker_identity(&mut session, &name).await?;
        let body = if let Some(prompt) = &context.prompt {
            let project = context
                .config
                .project(&session.project)
                .context("Worker project disappeared")?;
            crate::prompt::prepare_prompt(&context.config, &session, project, prompt)?
        } else {
            body
        };
        // The worker is not registered yet, so its project comes from the plan's snapshot.
        let mut options = request.options.clone();
        options.projects.recipient = context
            .config
            .project(&session.project)
            .map(|project| project.id.clone())
            .unwrap_or_default();
        let task = sessions
            .create_task_with(
                sessions.sender_participant(&caller).await?,
                crate::tasks::Participant {
                    name: session.name.clone(),
                    identity: session.state_id.clone(),
                },
                body,
                Some(crate::tasks::WorkerTask {
                    session: session.name.clone(),
                    parent: caller.clone(),
                    durable,
                }),
                options,
            )
            .await?;
        session.task_id = task.id.clone();

        if let Err(error) = self.register_task_worker(&session, durable).await {
            sessions
                .record_worker_failure(
                    &session,
                    crate::session::WorkerFailureCause::RegistrationFailed(format!("{error:#}")),
                )
                .await;
            return Err(error);
        }

        // Admission: the worker guard and exclusive boundary keep the count and queue still.
        let queue = &self.app.services.worker_queue;
        let max_running = context.config.daemon.workers.max_running;
        // No cap: skip the task-store read that counting slots needs.
        if max_running != 0 && !queue.admits(max_running, self.occupied_slots().await) {
            let ahead = queue.len();
            sessions.announce_sessions().await;
            let queued = QueuedStart {
                key: QueuedKey {
                    task: task.id.clone(),
                    session: session.name.clone(),
                    identity: session.state_id.clone(),
                },
                root_generation: (caller == crate::tasks::HOST)
                    .then(|| self.app.config_authority.root_generation()),
                parent: caller,
                project: session.project.clone(),
                template: request.template.trim().to_owned(),
                durable,
                queued_ms: crate::clock::unix_ms(),
                granted: QueuedAccess {
                    permissions: session.permissions.clone(),
                    workers: session.workers.clone(),
                },
                request,
                worktree: None,
            };
            return Ok((
                WorkerSpawn {
                    task,
                    session: session.name,
                    queued_ahead: Some(ahead),
                },
                Some(queued),
            ));
        }

        self.launch(&session, durable).await?;
        Ok((
            WorkerSpawn {
                task,
                session: session.name,
                queued_ahead: None,
            },
            None,
        ))
    }

    /// Start a registered worker and queue its prompt. Keep failed durable sessions for
    /// diagnosis; their checkout reference prevents allocation rollback.
    async fn launch(&self, session: &SessionCfg, durable: bool) -> Result<()> {
        let sessions = &self.app.sessions;
        if let Err(error) = sessions.start(&session.name).await {
            sessions
                .record_worker_failure(
                    session,
                    crate::session::WorkerFailureCause::StartFailed(format!("{error:#}")),
                )
                .await;
            if !durable {
                sessions.forget(&session.name).await;
            }
            return Err(error);
        }
        sessions.announce_sessions().await;
        sessions
            .queue_delivery(&session.name, WORKER_PROMPT.into())
            .await;
        Ok(())
    }

    pub(crate) async fn set_access(
        &self,
        name: &str,
        expected_task: &str,
        permissions: crate::config::AgentPermissions,
        policy: Option<crate::config::WorkerPolicy>,
    ) -> Result<()> {
        let owner = self.clone();
        let name = name.to_owned();
        let expected_task = expected_task.to_owned();
        self.app
            .sessions
            .owned_session_operation(async move {
                let mut session = owner
                    .app
                    .sessions
                    .session_cfg(&name)
                    .await
                    .context("Worker no longer exists")?;
                anyhow::ensure!(session.worker, "Session is not a worker");
                anyhow::ensure!(
                    !expected_task.is_empty() && session.task_id == expected_task,
                    "Worker relationship changed. Reload the worker before editing access."
                );
                session.permissions.clone_from(&permissions);
                if let Some(policy) = policy {
                    session.workers = policy;
                }
                if owner
                    .configuration()
                    .config()
                    .await
                    .session(&name)
                    .is_some()
                {
                    owner
                        .configuration()
                        .update_cfg(ConfigMutation::Agents, |cfg| {
                            let saved = cfg
                                .sessions
                                .iter_mut()
                                .find(|s| s.state_id == session.state_id)
                                .context("Worker identity changed")?;
                            saved.permissions = permissions;
                            saved.workers = session.workers.clone();
                            Ok(())
                        })
                        .await?;
                    owner.app.sessions.sync_from_config().await;
                } else {
                    owner
                        .app
                        .sessions
                        .set_temporary_worker_access(&session)
                        .await?;
                }
                owner.app.sessions.announce_sessions().await;
                Ok(())
            })
            .await
    }

    /// The project `caller` spawns workers in: its own, or the one the user names.
    pub(crate) async fn worker_project(&self, caller: &str, requested: &str) -> Result<String> {
        self.project_in_scope(caller, requested, ProjectScope::Project)
            .await
    }

    /// The project a request names, for an action `caller` may take in `scope`.
    pub(crate) async fn project_in_scope(
        &self,
        caller: &str,
        requested: &str,
        scope: ProjectScope,
    ) -> Result<String> {
        project(
            &*self.configuration().config().await,
            caller,
            &self.app.sessions.worker_caller(caller).await,
            requested,
            scope,
        )
    }
}

#[cfg(test)]
#[path = "workers_tests.rs"]
pub(crate) mod tests;

/// Workers occupying a slot among `rows` (workers holding a process): their own task is
/// still open, and they are not waiting on an open worker task they spawned. A parent
/// waiting on a queued child would otherwise hold the slot the child needs.
pub(crate) fn occupied(
    rows: &[crate::session::RunningWorker],
    tasks: &[crate::tasks::Task],
) -> usize {
    let open = |task: &&crate::tasks::Task| !task.status.is_terminal();
    rows.iter()
        .filter(|row| {
            tasks
                .iter()
                .filter(open)
                .any(|task| task.id == row.task && task.to_id == row.identity)
        })
        .filter(|row| {
            !tasks
                .iter()
                .filter(open)
                .any(|task| task.worker.is_some() && task.from_id == row.identity)
        })
        .count()
}

/// A queued entry's standing, read without the session boundary and read again under it.
enum Entry {
    /// Its task finished or was removed, or its worker is gone: drop the entry.
    /// `ours` says the session still exists as the queued worker's own.
    Gone {
        ours: bool,
        session: Option<Box<SessionCfg>>,
    },
    /// Someone started the session directly; the entry leaves without a slot.
    Started(Box<SessionCfg>),
    Waiting(Box<SessionCfg>),
    /// The task store could not answer; try again on a later tick.
    Unknown,
}

/// Starting queued spawns. Maintenance calls `dispatch_queued` each tick while the queue
/// is non-empty; a slot frees within a tick of a worker's task ending or its exit.
impl Workers {
    /// Slots in use, as [`occupied`] counts them. A follow-up that reopens a finished
    /// task makes its worker count again, which can briefly exceed the cap.
    pub(crate) async fn occupied_slots(&self) -> usize {
        let rows = self.app.sessions.running_worker_rows().await;
        if rows.is_empty() {
            return 0;
        }
        match self.app.sessions.task_store().all_tasks_async().await {
            Ok(tasks) => occupied(&rows, &tasks),
            Err(error) => {
                // Unknown task states admit nothing; the next tick retries.
                tracing::warn!("worker admission: tasks unreadable: {error:#}");
                usize::MAX
            }
        }
    }

    pub(crate) async fn dispatch_queued(&self) {
        let queue = self.app.services.worker_queue.clone();
        let Some(_claim) = queue.claim_dispatch() else {
            return;
        };
        // Entries that leave without a slot go wherever they stand, so "N ahead" stays true.
        // Each check runs without the exclusive boundary first: a full queue must not take
        // it every tick.
        for key in queue.keys() {
            if matches!(
                self.entry(&key).await,
                Entry::Gone { .. } | Entry::Started(_)
            ) {
                self.bounded(key, false).await;
            }
        }
        while let Some(key) = queue.front()
            && matches!(self.entry(&key).await, Entry::Waiting(_))
            && self.slot_free().await
        {
            if !self.bounded(key, true).await {
                break;
            }
        }
    }

    /// Settle (or with `start`, start) one entry under the exclusive boundary.
    async fn bounded(&self, key: QueuedKey, start: bool) -> bool {
        let workers = self.clone();
        self.configuration()
            .session_request(
                self.app
                    .sessions
                    .owned_session_operation(Box::pin(async move {
                        workers.dispatch_entry(&key, start).await
                    })),
            )
            .await
    }

    async fn slot_free(&self) -> bool {
        let max = self
            .configuration()
            .config()
            .await
            .daemon
            .workers
            .max_running;
        max == 0 || self.occupied_slots().await < max as usize
    }

    /// Find the queued worker by identity, so a rename does not lose it.
    async fn entry(&self, key: &QueuedKey) -> Entry {
        let sessions = &self.app.sessions;
        let Some(session) = sessions.session_cfg_by_identity(&key.identity).await else {
            return Entry::Gone {
                ours: false,
                session: None,
            };
        };
        if session.task_id != key.task {
            return Entry::Gone {
                ours: false,
                session: None,
            };
        }
        let session = Box::new(session);
        if sessions.worker_running(&session.name).await {
            return Entry::Started(session);
        }
        match sessions.task_store().task_any_async(&key.task).await {
            Ok(Some(task)) if task.status == crate::tasks::Status::Queued => {
                Entry::Waiting(session)
            }
            Ok(_) => Entry::Gone {
                ours: true,
                session: Some(session),
            },
            Err(error) => {
                tracing::warn!("queued worker {}: task unreadable: {error:#}", key.session);
                Entry::Unknown
            }
        }
    }

    /// Under the exclusive boundary and worker guard, read the entry again, then drop,
    /// release or (with `start`, for the head) start it. Returns whether the queue moved.
    async fn dispatch_entry(&self, key: &QueuedKey, start: bool) -> bool {
        let sessions = &self.app.sessions;
        let _spawn = sessions.worker_registration_guard().await;
        let queue = &self.app.services.worker_queue;
        let session = match self.entry(key).await {
            Entry::Unknown => return false,
            Entry::Gone { ours, session } => {
                if let Some(entry) = queue.take(key) {
                    self.discard_queued(entry, ours, session.as_deref()).await;
                }
                return true;
            }
            Entry::Started(session) => {
                if let Some(entry) = queue.take(key) {
                    self.release_started(entry, &session).await;
                }
                return true;
            }
            Entry::Waiting(_) if !start || !self.slot_free().await => return false,
            Entry::Waiting(session) => *session,
        };
        let Some(mut entry) = queue.pop_front_if(key) else {
            return true;
        };
        let config = self.configuration().config().await;
        let session = match self.recheck_queued(&config, &entry, &session).await {
            Ok(current) => current,
            // No verdict yet: the entry keeps its place and the next dispatch tries again.
            Err(error) if error.is::<GrantUnavailable>() => {
                tracing::info!("queued worker {} waits: {error:#}", session.name);
                queue.push_front(entry);
                return false;
            }
            Err(error) => {
                sessions
                    .record_worker_failure(
                        &session,
                        crate::session::WorkerFailureCause::StartFailed(format!(
                            "queued worker could not start: {error:#}"
                        )),
                    )
                    .await;
                self.discard_queued(entry, true, Some(&session)).await;
                return true;
            }
        };
        let started = self.launch(&session, entry.durable).await;
        if let Some(mut tree) = entry.worktree.take() {
            if started.is_ok() {
                tree.keep();
            } else {
                tree.rollback().await;
            }
        }
        if let Err(error) = started {
            tracing::warn!("queued worker {} failed to start: {error:#}", session.name);
        }
        true
    }

    /// A queued worker started directly (`agent start`) bypassed the cap but never got
    /// its worker prompt, which only `launch` queues: deliver it while the task waits.
    async fn release_started(&self, mut entry: QueuedStart, session: &SessionCfg) {
        if let Some(mut tree) = entry.worktree.take() {
            tree.keep();
        }
        let queued = matches!(
            self.app.sessions.task_store().task_any_async(&entry.key.task).await,
            Ok(Some(task)) if task.status == crate::tasks::Status::Queued
        );
        if queued {
            self.app
                .sessions
                .queue_delivery(&session.name, WORKER_PROMPT.into())
                .await;
        }
    }

    /// The spawn waited without bound, so check its authority again as a new spawn would
    /// (SW-305): the same parent identity, an unrotated root credential, current policy.
    /// The worker gets the access a spawn would get now, narrowed by settings the worker
    /// editor changed during the wait.
    async fn recheck_queued(
        &self,
        config: &Config,
        entry: &QueuedStart,
        session: &SessionCfg,
    ) -> Result<SessionCfg> {
        self.queued_access(config, entry, session).await?;
        self.app
            .sessions
            .session_cfg_by_identity(&session.state_id)
            .await
            .context("Worker disappeared.")
    }

    async fn queued_access(
        &self,
        config: &Config,
        entry: &QueuedStart,
        session: &SessionCfg,
    ) -> Result<()> {
        let sessions = &self.app.sessions;
        // A run parent is no session: its grant is read again now.
        if let Some(run) = &entry.request.run {
            let run = run.current(&self.app).await?;
            let mut request = entry.request.clone();
            let context = run.caller();
            request.run = Some(run);
            return self
                .apply_current(config, entry, session, &context, request)
                .await;
        }
        // Resolve the parent by identity: a name can now belong to another agent.
        let parent = match entry.root_generation {
            Some(generation) => {
                anyhow::ensure!(
                    generation == self.app.config_authority.root_generation(),
                    "The root credential changed while the worker was queued."
                );
                crate::tasks::HOST.to_owned()
            }
            None => {
                sessions
                    .session_cfg_by_identity(&session.parent_id)
                    .await
                    .context("The worker's parent no longer exists.")?
                    .name
            }
        };
        let context = sessions.worker_caller(&parent).await;
        match (&context, entry.root_generation) {
            (Caller::Root, Some(_)) => {}
            (Caller::Agent { identity, .. }, None) if *identity == session.parent_id => {}
            _ => bail!("The worker's parent changed while the worker was queued."),
        }
        let mut request = entry.request.clone();
        request.caller = parent;
        self.apply_current(config, entry, session, &context, request)
            .await
    }

    /// Prepares the spawn again as `context` would make it now and gives the worker that
    /// access, keeping the worker editor's narrowing edits made during the wait.
    async fn apply_current(
        &self,
        config: &Config,
        entry: &QueuedStart,
        session: &SessionCfg,
        context: &Caller,
        request: WorkerRequest,
    ) -> Result<()> {
        let sessions = &self.app.sessions;
        let templates = self.app.services.templates.list().await;
        let current = prepare(config, context, &templates, request)?;
        anyhow::ensure!(
            current.session.project == entry.project,
            "Worker project changed."
        );
        let project = config
            .project(&entry.project)
            .context("Worker project disappeared.")?;
        sessions
            .resolve_worktree(project, &session.worktree)
            .await?;
        let next = keep_queued_edits(&entry.granted, session, current.session, &project.id);
        if next.permissions != session.permissions || next.workers != session.workers {
            self.set_access(
                &session.name,
                &session.task_id,
                next.permissions,
                Some(next.workers),
            )
            .await?;
        }
        Ok(())
    }

    /// A one-shot worker that never ran leaves no row behind. A durable one stays stopped
    /// for diagnosis and keeps its checkout; a checkout nobody references is removed.
    async fn discard_queued(
        &self,
        mut entry: QueuedStart,
        ours: bool,
        session: Option<&SessionCfg>,
    ) {
        if ours
            && !entry.durable
            && let Some(session) = session
        {
            self.app.sessions.forget(&session.name).await;
        }
        if let Some(mut tree) = entry.worktree.take() {
            if ours && entry.durable {
                tree.keep();
            } else {
                tree.rollback().await;
            }
        }
    }
}

impl Workers {
    /// Register the task-owned session while the application retains its spawn guard.
    /// The application records task failure if durable configuration cannot commit.
    async fn register_task_worker(&self, session: &SessionCfg, durable: bool) -> Result<()> {
        if durable {
            self.configuration()
                .update_cfg(ConfigMutation::Agents, |cfg| {
                    if cfg.session(&session.name).is_some()
                        || cfg
                            .host_terminals
                            .iter()
                            .any(|tab| tab.name == session.name)
                    {
                        bail!("worker name became unavailable: {}", session.name);
                    }
                    cfg.sessions.push(session.clone());
                    Ok(())
                })
                .await?;
            self.app.sessions.sync_from_config().await;
        } else {
            self.app.sessions.register_temporary_worker(session).await;
        }

        Ok(())
    }
}
