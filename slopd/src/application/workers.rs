//! Worker policy and checkout/task/session orchestration, including cancellation rollback
//! and admission under the running-worker cap (`worker_queue.rs` holds the waiting spawns).
//! Session owns caller facts, identity reservation, registration and lifecycle guards.
use super::worker_queue::{QueuedKey, QueuedStart};
use super::worktrees::WorktreeRequest;
use crate::agent_templates::AgentTemplate;
use crate::application::worktrees::Worktrees;
use crate::config::transactions::ConfigMutation;
use crate::config::{AgentPermissions, Config, NetworkMode, ProjectScope, SessionCfg};
use crate::session::SessionRuntime;
use anyhow::{Context, Result, anyhow, bail};
use std::sync::Arc;

/// A new worker's first message. `task accept` prints the task, how to report on it and
/// where the briefing is, so apps without session-start hooks need nothing else.
const WORKER_PROMPT: &str =
    "You are a SlopWorld worker. Run `slopctl task accept` and follow what it prints.";

#[derive(Debug, Clone)]
pub struct WorkerSpawn {
    pub worktree: String,
    pub task: crate::tasks::Task,
    pub session: String,
    /// Set when the worker waits for a slot: queued spawns that start before it.
    pub queued_ahead: Option<usize>,
}

/// The first stage's outcome; holding it keeps the worker name reserved.
struct SpawnPlan {
    request: WorkerRequest,
    name: crate::session::WorkerName,
    session: SessionCfg,
    checkout: Option<NewCheckout>,
    config: Arc<Config>,
    /// Rendered for the new session, this replaces the request's body as the task's text.
    prompt: Option<String>,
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
    pub permissions: AgentPermissions,
}

/// A run as it may spawn now, or why it no longer may, and the flow files that say so.
struct CurrentRun {
    run: Result<RunCaller>,
    /// The ID of the run's project.
    project: String,
    /// None when no file decided it.
    files: Option<crate::flows::library::ProjectFiles>,
}

/// What dispatch may do with a queued entry under the exclusive boundary. A flow run's spawn
/// comes with its run's grant, read before the boundary.
enum Dispatch {
    /// Let it leave the queue if its task ended or its worker runs; never start it.
    Settle(Option<Box<CurrentRun>>),
    /// Start it too.
    Start(Option<Box<CurrentRun>>),
}

impl RunCaller {
    /// The run as it may spawn now, from one read of the run's grant, as the run's next
    /// step reads it: within its pinned limits. A run without pinned limits, or a flow that is
    /// gone, refuses ([`CurrentRun::run`]). An error here is no verdict: the flow's check found
    /// no free child, or the read failed. The read may wait on evaluation children, so it never
    /// runs under the exclusive boundary.
    async fn current(&self, app: &super::Application) -> Result<Box<CurrentRun>> {
        use crate::flows::engine::host::Gone;
        let current = |grant: Result<_, Gone>, files| {
            Box::new(CurrentRun {
                run: grant
                    .map(|grant: crate::flows::engine::host::Grant| Self {
                        permissions: grant.permissions,
                        ..self.clone()
                    })
                    .map_err(|gone| anyhow!("{}", gone.message())),
                project: self.project_id.clone(),
                files,
            })
        };
        let Some(limits) = &self.limits else {
            return Ok(current(Err(Gone::Unpinned), None));
        };
        let (grant, files) = super::flows::Flows::new(app)
            .read_run_grant(crate::flows::engine::host::RunGrant {
                project: &self.project_id,
                flow: &self.flow,
                limits,
            })
            .await
            .context("reading the flow's grant")?;
        Ok(current(grant, files))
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
        permissions: AgentPermissions,
    },
    HostTerminal,
    Missing,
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
    // Before the lookup, so an agent confined to its project cannot tell another's name from
    // an unknown one.
    let confined = caller_project.filter(|_| scope != ProjectScope::All);
    if let Some(own) = confined
        && own != project
    {
        bail!("caller {caller} may act only in project {own}");
    }
    if cfg.project(project).is_none() {
        if confined.is_some() {
            bail!("no such project: {project}");
        }
        let names: Vec<_> = cfg.projects.iter().map(|p| p.name.as_str()).collect();
        bail!("no such project: {project} (known: {})", names.join(", "));
    }
    Ok(project.to_owned())
}

pub(crate) fn template(
    caller: &str,
    context: &Caller,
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
        Caller::Agent { permissions, .. } => {
            if !permissions.spawn.allowed() {
                bail!("This agent cannot spawn workers: it needs the Spawn workers permission.");
            }
        }
    }
    templates
        .iter()
        .find(|template| template.name == requested)
        .cloned()
        .ok_or_else(|| anyhow!("no such agent template: {requested}"))
}

/// Checks a spawn request against current policy and builds the worker's session from its
/// template. The session gets its name, checkout and task later.
pub(crate) fn prepare(
    cfg: &Config,
    context: &Caller,
    templates: &[AgentTemplate],
    request: &WorkerRequest,
) -> Result<SessionCfg> {
    if request.body.trim().is_empty() {
        bail!("Worker task text cannot be empty.");
    }
    let requested_name = request.name.trim();
    if !requested_name.is_empty() {
        crate::session::check_name(requested_name)?;
    }
    let caller = request.caller.trim();
    if caller.is_empty() {
        bail!("a worker needs a caller identity");
    }
    let scope = match context {
        Caller::Agent { permissions, .. } => permissions.spawn,
        Caller::Root | Caller::HostTerminal | Caller::Missing => ProjectScope::All,
    };
    let project = project(cfg, caller, context, &request.project, scope)?;
    let template = template(caller, context, request.template.trim(), templates)?;
    let mut session =
        worker_session_from_template(&template, "worker-validation".into(), &project, caller);
    let p = cfg
        .project(&project)
        .ok_or_else(|| anyhow!("no such project: {project}"))?;
    if let Caller::Agent {
        identity,
        permissions,
        project: own,
    } = context
    {
        session.parent_id.clone_from(identity);
        // No more than the parent may do itself now, in the worker's project.
        let ceiling = if own.trim() == project {
            permissions.clone()
        } else {
            permissions.elsewhere()
        };
        session.permissions = std::mem::take(&mut session.permissions).intersect(&ceiling);
    } else {
        session.parent_id = crate::tasks::HOST.into();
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
    Ok(session)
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
                let actor = request.actor.clone();
                let created = Box::pin(worktrees.create_worktree(request)).await?;
                Ok((
                    created.id.clone(),
                    Self {
                        worktrees,
                        id: Some(created.id),
                        actor,
                    },
                ))
            }))
            .await
    }

    pub(super) async fn rollback(&mut self) {
        let Some(id) = self.id.take() else { return };
        if let Err(error) = self.worktrees.remove_new(id, self.actor.clone()).await {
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
        let actor = self.actor.clone();
        tokio::spawn(async move {
            if let Err(error) = worktrees.remove_new(id, actor).await {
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
    async fn plan(&self, mut request: WorkerRequest, prompt: Option<String>) -> Result<SpawnPlan> {
        request.name = request.name.trim().to_owned();
        request.caller = request.caller.trim().to_owned();
        let config = self.configuration().config().await;
        let context = self.caller(&request).await;
        // The spawner as captured with its context: the host, a run, or the agent by identity.
        let spawner = match (&context, &request.run) {
            (_, Some(run)) => crate::application::flow_events::actor(&run.label, None),
            (Caller::Agent { identity, .. }, None) => crate::flows::events::Actor::Agent {
                id: identity.clone(),
                name: request.caller.clone(),
            },
            _ => crate::flows::events::Actor::Host,
        };
        let templates = self.app.services.templates.list().await;
        let mut session = prepare(&config, &context, &templates, &request)?;
        let p = config
            .project(&session.project)
            .context("prepared worker project disappeared")?;
        let checkout = match &request.checkout {
            WorkerCheckout::Existing(selector) => {
                let id = crate::worktrees::resolution::selected_id(
                    &self.app.sessions.worktree_records(),
                    p,
                    selector,
                )?;
                self.app.sessions.resolve_worktree(p, &id).await?;
                session.worktree = id;
                None
            }
            WorkerCheckout::New { base, name } => {
                let checkout = self
                    .worktrees()
                    .worktree_base_checkout(&request.caller, &session.project, base)
                    .await?;
                Some(NewCheckout {
                    checkout,
                    revision: base.clone(),
                    request: WorktreeRequest {
                        project: session.project.clone(),
                        name: name.clone(),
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
                    .reserve_numbered_worker_name(
                        &run.worker_base_name(&request.name, &request.template),
                    )
                    .await?
            }
            None => {
                sessions
                    .reserve_worker_name(&session.project, &request.caller, &request.name)
                    .await?
            }
        };
        Ok(SpawnPlan {
            request,
            name,
            session,
            checkout,
            config,
            prompt,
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

    /// The boundary was released: prepare the worker again from the current policy, template
    /// and caller, and recheck its project and checkout. Only the checkout and the reserved
    /// name are the plan's.
    async fn revalidate(&self, plan: &mut SpawnPlan) -> Result<()> {
        let config = self.configuration().config().await;
        let context = self.caller(&plan.request).await;
        let templates = self.app.services.templates.list().await;
        let current = prepare(&config, &context, &templates, &plan.request)?;
        anyhow::ensure!(
            current.project == plan.session.project,
            "Worker project changed."
        );
        let project = config
            .project(&plan.session.project)
            .context("Worker project disappeared.")?;
        self.app
            .sessions
            .resolve_worktree(project, &plan.session.worktree)
            .await?;
        plan.session = SessionCfg {
            worktree: std::mem::take(&mut plan.session.worktree),
            ..current
        };
        plan.config = config;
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
            checkout: _,
            config,
            prompt,
        } = plan;
        let durable = request.durable;
        let sessions = &self.app.sessions;
        let _spawn = sessions.worker_registration_guard().await;
        sessions.claim_worker_identity(&mut session, &name).await?;
        let body = if let Some(prompt) = &prompt {
            let project = config
                .project(&session.project)
                .context("Worker project disappeared")?;
            crate::prompt::prepare_prompt(&config, &session, project, prompt)?
        } else {
            request.body.clone()
        };
        // The worker is not registered yet, so its project comes from the plan's snapshot.
        let mut options = request.options.clone();
        options.raw = config.command_of(&session).contains("slopctl worker-hook");
        options.projects.recipient = config
            .project(&session.project)
            .map(|project| project.id.clone())
            .unwrap_or_default();
        let task = sessions
            .create_task_with(
                sessions.sender_participant(&request.caller).await?,
                crate::tasks::Participant {
                    name: session.name.clone(),
                    identity: session.state_id.clone(),
                },
                body,
                Some(crate::tasks::WorkerTask {
                    session: session.name.clone(),
                    parent: request.caller.clone(),
                    durable,
                }),
                options,
            )
            .await?;
        session.task_id = task.id.clone();

        // Admission: the worker guard and exclusive boundary keep the count and queue still.
        let queue = &self.app.services.worker_queue;
        let max_running = config.daemon.workers.max_running;
        // No cap: skip the task-store read that counting slots needs.
        let waits = max_running != 0 && !queue.admits(max_running, self.occupied_slots().await);
        // The recheck at the start grants the access. Until then the record holds none, so
        // however the worker leaves the queue, a later start finds nothing unchecked.
        if waits {
            session.permissions = AgentPermissions::none();
        }

        if let Err(error) = self.register_task_worker(&session, durable).await {
            sessions
                .record_worker_failure(
                    &session,
                    crate::session::WorkerFailureCause::RegistrationFailed(format!("{error:#}")),
                )
                .await;
            return Err(error);
        }

        if waits {
            let ahead = queue.len();
            sessions.announce_sessions().await;
            let queued = QueuedStart {
                key: QueuedKey {
                    task: task.id.clone(),
                    session: session.name.clone(),
                    identity: session.state_id.clone(),
                },
                root_generation: (request.caller == crate::tasks::HOST)
                    .then(|| self.app.config_authority.root_generation()),
                parent: request.caller.clone(),
                project: session.project.clone(),
                template: request.template.trim().to_owned(),
                durable,
                queued_ms: crate::clock::unix_ms(),
                ceiling: None,
                request,
                worktree: None,
            };
            return Ok((
                WorkerSpawn {
                    worktree: session.worktree,
                    task,
                    session: session.name,
                    queued_ahead: Some(ahead),
                },
                Some(queued),
            ));
        }

        let task = self.launch(&session, durable).await?.unwrap_or(task);
        Ok((
            WorkerSpawn {
                worktree: session.worktree,
                task,
                session: session.name,
                queued_ahead: None,
            },
            None,
        ))
    }

    /// Start a registered worker and queue only the fallback prompt. Keep failed durable sessions for
    /// diagnosis; their checkout reference prevents allocation rollback.
    async fn launch(
        &self,
        session: &SessionCfg,
        durable: bool,
    ) -> Result<Option<crate::tasks::Task>> {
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
        self.fallback_prompt(session).await
    }

    async fn fallback_prompt(&self, session: &SessionCfg) -> Result<Option<crate::tasks::Task>> {
        let sessions = &self.app.sessions;
        let task = sessions
            .task_store()
            .task_any_async(&session.task_id)
            .await?;
        if task
            .as_ref()
            .is_some_and(|t| t.status == crate::tasks::Status::Queued && t.turn.is_none())
        {
            sessions
                .queue_delivery(&session.name, WORKER_PROMPT.into())
                .await;
        }
        Ok(task)
    }

    /// Save what the user gives a worker. While it waits for a slot that is only a limit: the
    /// recheck at its start decides, and may grant less.
    pub(crate) async fn set_access(
        &self,
        name: &str,
        expected_task: &str,
        permissions: AgentPermissions,
    ) -> Result<()> {
        let owner = self.clone();
        let name = name.to_owned();
        let expected_task = expected_task.to_owned();
        self.app
            .sessions
            .owned_session_operation(async move {
                let session = owner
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
                let queue = &owner.app.services.worker_queue;
                if let Some(key) = queue.key_of(&session.state_id)
                    && queue.limit_access(&key, &permissions)
                    // An entry whose task ended no longer waits, so the record takes the access
                    // too. A start before the entry is dropped still rechecks within the limit.
                    && !matches!(owner.entry(&key).await, Entry::Gone(_))
                {
                    return Ok(());
                }
                owner.grant(session, permissions).await
            })
            .await
    }

    /// Write a worker's access: a durable worker's to its record, a one-shot worker's to its
    /// live row. The caller holds the session boundary.
    async fn grant(&self, mut session: SessionCfg, permissions: AgentPermissions) -> Result<()> {
        session.permissions.clone_from(&permissions);
        let config = self.configuration().config().await;
        if config.session(&session.name).is_some() {
            self.configuration()
                .update_cfg(ConfigMutation::Agents, |cfg| {
                    let saved = cfg
                        .sessions
                        .iter_mut()
                        .find(|s| s.state_id == session.state_id)
                        .context("Worker identity changed")?;
                    saved.permissions = permissions;
                    Ok(())
                })
                .await?;
            self.app.sessions.sync_from_config().await;
        } else {
            self.app
                .sessions
                .set_temporary_worker_access(&session)
                .await?;
        }
        self.app.sessions.announce_sessions().await;
        Ok(())
    }

    /// The project `caller` acts in unless it may reach others: its own, or the one the user
    /// names.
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
    /// Its task finished or was removed, or its worker is gone: drop the entry. Holds the
    /// session when it still exists as the queued worker's own.
    Gone(Option<Box<SessionCfg>>),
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
            match self.entry(&key).await {
                Entry::Gone(_) => {
                    self.bounded(key, Dispatch::Settle(None)).await;
                }
                Entry::Started(_) => {
                    if let Some(run) = self.current_run(&key).await {
                        self.bounded(key, Dispatch::Settle(run)).await;
                    }
                }
                Entry::Waiting(_) | Entry::Unknown => {}
            }
        }
        while let Some(key) = queue.front()
            && matches!(self.entry(&key).await, Entry::Waiting(_))
            && self.slot_free().await
        {
            let Some(run) = self.current_run(&key).await else {
                break;
            };
            if !self.bounded(key, Dispatch::Start(run)).await {
                break;
            }
        }
    }

    /// The grant of the flow run that spawned this entry, if one did. The outer None is no
    /// verdict yet: the entry keeps its place and the next tick tries again.
    async fn current_run(&self, key: &QueuedKey) -> Option<Option<Box<CurrentRun>>> {
        let Some(run) = self.app.services.worker_queue.run(key) else {
            return Some(None);
        };
        match run.current(&self.app).await {
            Ok(current) => Some(Some(current)),
            Err(error) => {
                tracing::info!("queued worker {} waits: {error:#}", key.session);
                None
            }
        }
    }

    /// A worker was started by hand: if it was waiting for a slot, recheck it and give it its
    /// access now, before the request ends, so its first request does not find it without.
    /// A flow run's worker waits for the next dispatch, since its run's grant cannot be read
    /// under the boundary, which the caller holds.
    pub(crate) async fn settle_started(&self, name: &str) {
        let queue = &self.app.services.worker_queue;
        let Some(session) = self.app.sessions.session_cfg(name).await else {
            return;
        };
        let Some(key) = queue.key_of(&session.state_id) else {
            return;
        };
        let workers = self.clone();
        self.app
            .sessions
            .owned_session_operation(Box::pin(async move {
                Box::pin(workers.dispatch_entry(&key, Dispatch::Settle(None))).await
            }))
            .await;
    }

    /// The workers waiting for a slot in the project with this name, sorted.
    pub(crate) async fn waiting_in(&self, project: &str) -> Vec<String> {
        let mut names = Vec::new();
        for key in self.app.services.worker_queue.keys_in(project) {
            // By identity: the worker may have been renamed, or removed and not yet dropped.
            if let Some(session) = self
                .app
                .sessions
                .session_cfg_by_identity(&key.identity)
                .await
            {
                names.push(session.name);
            }
        }
        names.sort();
        names
    }

    /// Settle or start one entry under the exclusive boundary.
    async fn bounded(&self, key: QueuedKey, dispatch: Dispatch) -> bool {
        let workers = self.clone();
        self.configuration()
            .session_request(
                self.app
                    .sessions
                    .owned_session_operation(Box::pin(async move {
                        Box::pin(workers.dispatch_entry(&key, dispatch)).await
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
            return Entry::Gone(None);
        };
        if session.task_id != key.task {
            return Entry::Gone(None);
        }
        let session = Box::new(session);
        if sessions.worker_running(&session.name).await {
            return Entry::Started(session);
        }
        match sessions.task_store().task_any_async(&key.task).await {
            Ok(Some(task)) if task.status == crate::tasks::Status::Queued => {
                Entry::Waiting(session)
            }
            Ok(_) => Entry::Gone(Some(session)),
            Err(error) => {
                tracing::warn!("queued worker {}: task unreadable: {error:#}", key.session);
                Entry::Unknown
            }
        }
    }

    /// Under the exclusive boundary and worker guard, read the entry again, then drop,
    /// release or (if `dispatch` says so, for the head) start it. Returns whether the queue
    /// moved.
    async fn dispatch_entry(&self, key: &QueuedKey, dispatch: Dispatch) -> bool {
        let sessions = &self.app.sessions;
        let _spawn = sessions.worker_registration_guard().await;
        let queue = &self.app.services.worker_queue;
        let (start, run) = match dispatch {
            Dispatch::Settle(run) => (false, run),
            Dispatch::Start(run) => (true, run),
        };
        let session = match self.entry(key).await {
            Entry::Unknown => return false,
            Entry::Gone(session) => {
                if let Some(entry) = queue.take(key) {
                    self.discard_queued(entry, session.as_deref()).await;
                }
                return true;
            }
            Entry::Started(session) => {
                if !self.grant_stands(key, run.as_deref()).await {
                    return false;
                }
                if let Some(entry) = queue.take(key) {
                    self.release_started(entry, &session, run).await;
                }
                return true;
            }
            Entry::Waiting(session) => *session,
        };
        if !start || !self.slot_free().await || !self.grant_stands(key, run.as_deref()).await {
            return false;
        }
        let Some(mut entry) = queue.pop_front_if(key) else {
            return true;
        };
        let config = self.configuration().config().await;
        let session = match self.recheck_queued(&config, &entry, &session, run).await {
            Ok(current) => current,
            Err(error) => {
                sessions
                    .record_worker_failure(
                        &session,
                        crate::session::WorkerFailureCause::StartFailed(format!(
                            "queued worker could not start: {error:#}"
                        )),
                    )
                    .await;
                self.discard_queued(entry, Some(&session)).await;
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

    /// Whether an entry can be rechecked now: a flow run's needs its grant, read before the
    /// boundary, and the flow files that decided it must still be the saved ones. Otherwise
    /// the next tick reads it again.
    async fn grant_stands(&self, key: &QueuedKey, run: Option<&CurrentRun>) -> bool {
        let Some(current) = run else {
            return self.app.services.worker_queue.run(key).is_none();
        };
        let Some(files) = &current.files else {
            return true;
        };
        super::flows::Flows::new(&self.app)
            .unchanged(&current.project, files)
            .await
            .unwrap_or_else(|error| {
                tracing::warn!("rereading the flow files of a queued spawn: {error:#}");
                false
            })
    }

    /// A worker started by hand skips the queue but not the recheck: refused, it runs on
    /// without access. Direct starts already received their launch argument. Only hookless
    /// workers still need the pointer when their queue entry is released.
    async fn release_started(
        &self,
        mut entry: QueuedStart,
        session: &SessionCfg,
        run: Option<Box<CurrentRun>>,
    ) {
        if let Some(mut tree) = entry.worktree.take() {
            tree.keep();
        }
        let config = self.configuration().config().await;
        if let Err(error) = self.queued_access(&config, &entry, session, run).await {
            tracing::warn!(
                "worker {} was started from the queue and gets no access: {error:#}",
                session.name
            );
        }
        if let Err(error) = self.fallback_prompt(session).await {
            tracing::warn!("queued worker {}: {error:#}", session.name);
        }
    }

    /// The spawn waited without bound, so check its authority again as a new spawn would
    /// (SW-305): the same parent identity, an unrotated root credential, current policy.
    /// The worker gets the access a spawn would get now, within what the user saved in the
    /// worker editor during the wait.
    async fn recheck_queued(
        &self,
        config: &Config,
        entry: &QueuedStart,
        session: &SessionCfg,
        run: Option<Box<CurrentRun>>,
    ) -> Result<SessionCfg> {
        self.queued_access(config, entry, session, run).await?;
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
        run: Option<Box<CurrentRun>>,
    ) -> Result<()> {
        let sessions = &self.app.sessions;
        // A run parent is no session: its grant was read again for this dispatch.
        if let Some(current) = run {
            let run = current.run?;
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
    /// access, within the entry's ceiling.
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
        let current = prepare(config, context, &templates, &request)?;
        anyhow::ensure!(current.project == entry.project, "Worker project changed.");
        let project = config
            .project(&entry.project)
            .context("Worker project disappeared.")?;
        sessions
            .resolve_worktree(project, &session.worktree)
            .await?;
        let access = match &entry.ceiling {
            Some(ceiling) => current.permissions.intersect(ceiling),
            None => current.permissions,
        };
        self.grant(session.clone(), access).await
    }

    /// A one-shot worker that never ran leaves no row behind. A durable one stays stopped
    /// for diagnosis and keeps its checkout; a checkout nobody references is removed.
    /// `session` is the worker's, when it still exists.
    async fn discard_queued(&self, mut entry: QueuedStart, session: Option<&SessionCfg>) {
        if !entry.durable
            && let Some(session) = session
        {
            self.app.sessions.forget(&session.name).await;
        }
        if let Some(mut tree) = entry.worktree.take() {
            if session.is_some() && entry.durable {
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
