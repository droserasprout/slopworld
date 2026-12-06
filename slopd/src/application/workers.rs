//! Worker policy and checkout/task/session orchestration, including cancellation rollback.
//! Session owns caller facts, identity reservation, registration and lifecycle guards.
use super::worktrees::WorktreeRequest;
use crate::agent_templates::AgentTemplate;
use crate::application::worktrees::Worktrees;
use crate::config::transactions::ConfigMutation;
use crate::config::{Config, NetworkMode, SessionCfg};
use crate::session::SessionRuntime;
use anyhow::{Context, Result, anyhow, bail};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct WorkerSpawn {
    pub task: crate::tasks::Task,
    pub session: String,
}

struct WorkerCommitContext {
    config: Config,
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

pub(crate) fn project(
    cfg: &Config,
    caller: &str,
    context: &Caller,
    requested: &str,
) -> Result<String> {
    let caller_project = match context {
        Caller::Root => None,
        Caller::Missing => bail!("no such caller session: {caller}"),
        Caller::HostTerminal => {
            bail!("A host terminal cannot own a worker. Choose an agent caller.")
        }
        Caller::Agent { project, .. } => {
            let project = project.trim();
            if project.is_empty() {
                bail!("caller {caller} has no project context");
            }
            Some(project)
        }
    };
    let requested = requested.trim();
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
    {
        bail!("caller {caller} may spawn workers only in project {own}");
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
    let project = project(cfg, &caller, context, &requested)?;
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
        session.permissions = session.permissions.intersect(permissions, &p.id);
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
    session
}

/// A newly allocated checkout belongs to the request until worker startup commits it.
/// On cancellation, a detached cleanup task removes it unless a failed durable session
/// still references it. Existing checkouts never enter this guard.
struct NewWorktree {
    worktrees: Worktrees,
    project: String,
    id: Option<String>,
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
                let project = request.project.clone();
                let created = Box::pin(worktrees.create_worktree(request)).await?;
                Ok((
                    created.id.clone(),
                    Self {
                        worktrees,
                        project,
                        id: Some(created.id),
                    },
                ))
            }))
            .await
    }

    async fn rollback(&mut self) {
        let Some(id) = self.id.take() else { return };
        if let Err(error) = self
            .worktrees
            .remove_worktree(self.project.clone(), id)
            .await
        {
            tracing::warn!("new worker worktree retained after failed startup: {error:#}");
        }
    }

    fn keep(&mut self) {
        self.id = None;
    }
}

impl Drop for NewWorktree {
    fn drop(&mut self) {
        let Some(id) = self.id.take() else { return };
        let worktrees = self.worktrees.clone();
        let project = self.project.clone();
        tokio::spawn(async move {
            if let Err(error) = worktrees.remove_worktree(project, id).await {
                tracing::warn!("new worker worktree retained after cancellation: {error:#}");
            }
        });
    }
}

/// Worker spawns take the runtime boundary per stage; owned commit outlives requester cancellation.
#[derive(Clone)]
pub(crate) struct Workers {
    sessions: Arc<SessionRuntime>,
    workspace: Arc<super::Workspace>,
    config_authority: Arc<super::ConfigAuthority>,
    services: Arc<super::Services>,
}

impl Workers {
    fn configuration(&self) -> super::Configuration {
        super::Configuration::from_parts(
            self.sessions.clone(),
            self.workspace.clone(),
            self.config_authority.clone(),
            self.services.clone(),
        )
    }

    pub(crate) fn new(application: &super::Application) -> Self {
        Self {
            sessions: application.sessions.clone(),
            workspace: application.workspace.clone(),
            config_authority: application.config_authority.clone(),
            services: application.services.clone(),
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
        })
        .await
    }

    #[cfg(test)]
    pub(crate) async fn create_worker(&self, request: WorkerRequest) -> Result<WorkerSpawn> {
        self.spawn(request, None, || async { Ok(()) }).await
    }

    pub(crate) async fn create_prompt_worker(
        &self,
        request: WorkerRequest,
        prompt: String,
    ) -> Result<WorkerSpawn> {
        self.spawn(request, Some(prompt), || async { Ok(()) }).await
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
                self.sessions
                    .owned_session_operation(Box::pin(async move {
                        let mut plan = plan;
                        let result = match manager.revalidate(&mut plan).await {
                            Ok(()) => manager.commit_worker(plan).await,
                            Err(error) => Err(error),
                        };
                        if let Some(owned) = &mut allocated {
                            if result.is_ok() {
                                owned.keep();
                            } else {
                                owned.rollback().await;
                            }
                        }
                        result
                    }))
                    .await
            })
            .await
    }

    /// Validate the request, reserve the worker name and settle what the checkout needs.
    async fn plan(&self, request: WorkerRequest, prompt: Option<String>) -> Result<SpawnPlan> {
        let config = self.configuration().config().await;
        let context = self.sessions.worker_caller(request.caller.trim()).await;
        let templates = self.services.templates.list().await;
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
                    &self.sessions.worktree_records(),
                    p,
                    &selector,
                )?;
                self.sessions.resolve_worktree(p, &id).await?;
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
                        base: String::new(),
                        path: String::new(),
                    },
                })
            }
        };
        let name = self
            .sessions
            .reserve_worker_name(&session.project, &caller, &name)
            .await?;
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
            NewWorktree::allocate(self.sessions.clone(), self.worktrees(), request).await?;
        plan.session.worktree = id;
        Ok((plan, Some(owned)))
    }

    /// The boundary was released: recheck policy, project and checkout against current state.
    async fn revalidate(&self, plan: &mut SpawnPlan) -> Result<()> {
        let config = self.configuration().config().await;
        let context = self.sessions.worker_caller(&plan.caller).await;
        let templates = self.services.templates.list().await;
        let current = prepare(&config, &context, &templates, plan.request.clone())?;
        anyhow::ensure!(
            current.session.project == plan.session.project,
            "Worker project changed."
        );
        let project = config
            .project(&plan.session.project)
            .context("Worker project disappeared.")?;
        self.sessions
            .resolve_worktree(project, &plan.session.worktree)
            .await?;
        plan.context.config = config;
        Ok(())
    }

    fn worktrees(&self) -> Worktrees {
        Worktrees::from_parts(
            self.sessions.clone(),
            self.workspace.clone(),
            self.config_authority.clone(),
            self.services.clone(),
        )
    }

    /// Persist the task before registering and starting the session. Keep failed durable
    /// sessions for diagnosis; their checkout reference prevents allocation rollback.
    async fn commit_worker(&self, plan: SpawnPlan) -> Result<WorkerSpawn> {
        let SpawnPlan {
            request: _,
            name,
            mut session,
            caller,
            body,
            durable,
            checkout: _,
            context,
        } = plan;
        let sessions = &self.sessions;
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
        let task = sessions
            .create_task_owned(
                sessions.task_participant(&caller).await?,
                crate::tasks::Participant {
                    name: session.name.clone(),
                    identity: session.state_id.clone(),
                },
                body,
                Some(crate::tasks::WorkerTask {
                    session: session.name.clone(),
                    parent: caller,
                    durable,
                }),
            )
            .await?;
        self.services
            .spawn_task_summary(self.config_authority.daemon_settings(), task.clone());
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

        if let Err(error) = sessions.start(&session.name).await {
            sessions
                .record_worker_failure(
                    &session,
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
            .queue_delivery(
                &session.name,
                context.config.daemon.instructions.worker_prompt.clone(),
            )
            .await;
        Ok(WorkerSpawn {
            task,
            session: session.name,
        })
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
        self.sessions
            .owned_session_operation(async move {
                let mut session = owner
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
                    owner.sessions.sync_from_config().await;
                } else {
                    owner.sessions.set_temporary_worker_access(&session).await?;
                }
                owner.sessions.announce_sessions().await;
                Ok(())
            })
            .await
    }

    pub(crate) async fn worker_project(&self, caller: &str, requested: &str) -> Result<String> {
        project(
            &self.configuration().config().await,
            caller,
            &self.sessions.worker_caller(caller).await,
            requested,
        )
    }
}

#[cfg(test)]
#[path = "workers_tests.rs"]
pub(crate) mod tests;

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
            self.sessions.sync_from_config().await;
        } else {
            self.sessions.register_temporary_worker(session).await;
        }

        Ok(())
    }
}
