//! Session target preparation and process startup.
//!
//! Resolve a StartPlan, create a silent tmux pane, attach its reader, then run the command.
//! The plan carries the same launch inputs through each stage and its failure cleanup.

use super::stop::{ReaderDisposition, finish_reader, reset_process_state, take_reader_for_abort};
use crate::sandbox::LaunchPlan;
use crate::session::*;
use anyhow::{Context, anyhow};

/// Resolved inputs for one start attempt, including host terminals and workers.
/// LaunchPlan describes sandbox execution; this also carries tmux and session setup.
struct StartPlan {
    session: SessionCfg,
    context: LaunchContext,
    cols: u16,
    rows: u16,
    role: SessionRole,
    dir: String,
    /// Sandbox details retained for redacted diagnostics; absent for host terminals.
    launch: Option<LaunchPlan>,
    /// Executable arguments for either launch mode. May contain credentials; never log directly.
    argv: Vec<String>,
}

impl StartPlan {
    fn is_worker(&self) -> bool {
        self.session.worker
    }
}

impl SessionRuntime {
    /// Find the configured or runtime session and resolve its project/worktree.
    async fn resolve_target(&self, cfg: &Config, name: &str) -> Result<(SessionCfg, ProjectCfg)> {
        let session = match cfg.session(name) {
            Some(session) => session.clone(),
            None => self
                .session_cfg(name)
                .await
                .ok_or_else(|| anyhow!("no such session: {name}"))?,
        };
        let project = if let Some(project) = cfg.project_of(&session) {
            self.resolve_worktree(project, &session.worktree).await?
        } else {
            self.project_for(cfg, &session).await.ok_or_else(|| {
                if session.project.is_empty() {
                    anyhow!("session {name} belongs to no project")
                } else {
                    anyhow!(
                        "session {name} belongs to project {}, which does not exist",
                        session.project
                    )
                }
            })?
        };
        Ok((session, project))
    }

    /// Starting revokes the name's earlier launch credential, so only a running tmux
    /// server may report the session absent. With the server up, a failed listing (tmux
    /// missing or broken) refuses the start instead of reading as "not running".
    async fn ensure_not_running(&self, name: &str) -> Result<()> {
        self.tmux
            .ensure_server()
            .await
            .with_context(|| format!("checking whether {name} is running"))?;
        if self
            .tmux
            .exists_checked(name)
            .await
            .with_context(|| format!("checking whether {name} is running"))?
        {
            bail!("Session {name} is already running.");
        }
        Ok(())
    }

    /// Resolve launch inputs, preparing directories and agent credentials for this attempt.
    async fn prepare_start(&self, name: &str, resume: bool) -> Result<StartPlan> {
        let cfg = self.config().await;
        let (mut session, project) = self.resolve_target(&cfg, name).await?;
        self.ensure_not_running(name).await?;
        if cfg.command_of(&session).trim().is_empty() {
            bail!("Session {name} has no command. Check its command settings.");
        }
        if session.worker {
            if session.task_id.trim().is_empty() || session.parent.trim().is_empty() {
                bail!("Worker {name} must have a task ID and a parent session.");
            }
            if cfg.network_of(&session, &project) == NetworkMode::None {
                bail!("Worker {name} needs network access to use the task API.");
            }
        }
        self.apply_resume_policy(&cfg, name, &mut session, resume)
            .await?;
        // Reuse terminal dimensions and a valid remembered host directory.
        let (cols, rows, role, host_path, context) = match self.live.read().await.get(name) {
            Some(live) => {
                if cfg.session(name).is_some()
                    && (live.role.is_host() || live.cfg.state_id != session.state_id)
                {
                    bail!(
                        "Session {name} has an incompatible live identity; reconcile it before starting."
                    );
                }
                (
                    live.cols,
                    live.rows,
                    live.role,
                    live.host_path.clone(),
                    live.launch.clone(),
                )
            }
            None => (
                Live::BOOT_COLS,
                Live::BOOT_ROWS,
                SessionRole::Agent(AgentLifetime::Durable),
                String::new(),
                LaunchContext::default(),
            ),
        };
        let dir = if role.is_host() && !host_path.trim().is_empty() {
            let remembered = expand(&host_path);
            if std::path::Path::new(&remembered).is_dir() {
                remembered
            } else {
                prepare_project_dir(&project)?
            }
        } else {
            prepare_project_dir(&project)?
        };
        if !std::path::Path::new(&dir).is_dir() {
            bail!("The working directory is not a directory: {dir}.");
        }

        // A launch receives self-scoped authority. Persist it for surviving panes,
        // and replace only earlier automatic grants, never manually issued authority.
        session.daemon_token = if role.is_host() {
            None
        } else {
            Some(
                self.config_authority
                    .mint_launch_credential(&session.name, &session.state_id)
                    .await
                    .context("minting agent daemon credential")?,
            )
        };

        let planned = build_start_plan(&cfg, &session, &project, role.is_host())
            .await
            .and_then(|launch| {
                let argv = match &launch {
                    Some(plan) => plan.lower(),
                    None => crate::sandbox::host_argv(&cfg, &session, &project)?,
                };
                Ok((launch, argv))
            });
        let (launch, argv) = match planned {
            Ok(planned) => planned,
            Err(error) => {
                self.revoke_failed_start_grants(&session.name, session.worker)
                    .await;
                return Err(error);
            }
        };

        Ok(StartPlan {
            session,
            context,
            cols,
            rows,
            role,
            dir,
            launch,
            argv,
        })
    }

    /// Resolve one-shot recovery separately from process and sandbox preparation.
    async fn apply_resume_policy(
        &self,
        cfg: &Config,
        name: &str,
        session: &mut SessionCfg,
        resume: bool,
    ) -> Result<()> {
        if resume {
            if session.worker || self.is_host(name).await || cfg.session(name).is_none() {
                bail!("Resume requires a saved, non-worker agent.");
            }
            if !super::resume::has_history(&cfg.command_of(session), session) {
                bail!("No supported saved conversation found for {name}.");
            }
            // Override this launch only; accepted configuration remains unchanged.
            session.auto_resume = true;
        }
        // New or cleared private state has no conversation to select. Do not open
        // an empty picker; never infer history from directory/process existence.
        if !resume
            && session.auto_resume
            && !super::resume::has_history(&cfg.command_of(session), session)
        {
            session.auto_resume = false;
            tracing::info!(session = %name, "starting fresh: no supported saved conversation found");
        }
        Ok(())
    }

    /// Create the placeholder pane and persist metadata needed for adoption. Returns the
    /// tmux identity of the session created; a failure removes it again.
    async fn launch_tmux(self: &Arc<Self>, name: &str, plan: &StartPlan) -> Result<String> {
        let pane = self.create_pane(name, plan).await?;
        if let Err(error) = self.persist_pane_metadata(name, plan).await {
            self.remove_created_pane(name, &pane).await;
            return Err(error);
        }
        Ok(pane)
    }

    /// Create the silent placeholder pane; returns the tmux identity of the session created.
    async fn create_pane(&self, name: &str, plan: &StartPlan) -> Result<String> {
        // Keep the pane silent until reader attachment to avoid losing early output.
        self.tmux
            .spawn(
                name,
                &plan.dir,
                plan.cols,
                plan.rows,
                &["sleep".into(), "2147483647".into()],
                plan.role.is_host(),
            )
            .await
            .map_err(|error| {
                if plan.is_worker() {
                    // tmux errors include arguments; keep worker credentials out of errors and logs.
                    tracing::warn!("could not create worker session {name}: tmux spawn failed");
                    anyhow!("could not create worker session {name}")
                } else {
                    error
                }
            })
    }

    /// Persist the pane metadata needed for adoption.
    async fn persist_pane_metadata(self: &Arc<Self>, name: &str, plan: &StartPlan) -> Result<()> {
        if plan.is_worker() {
            self.tmux.set_worker_config(name, &plan.session).await?;
            self.tmux
                .set_worker_worktree(name, &plan.session.project, &plan.session.worktree)
                .await?;
            let durable = plan.role.is_durable_agent();
            self.tmux
                .set_worker_metadata(
                    name,
                    &plan.session.parent,
                    &plan.session.task_id,
                    durable,
                    &plan.session.state_id,
                )
                .await
                .context("persisting essential worker metadata")?;
        }
        if plan.role.is_durable_agent() && !plan.is_worker() {
            self.tmux
                .set_agent_state_id(name, &plan.session.state_id)
                .await
                .context("persisting agent identity")?;
        }
        if plan.role.is_temporary_agent() && !plan.is_worker() {
            self.tmux
                .set_temporary_agent_config(name, &plan.session)
                .await
                .context("persisting temporary agent configuration")?;
        }
        if !plan.role.is_host() {
            self.tmux.retain_exit(name).await?;
        }
        if plan.role.is_host() {
            if let Err(error) = self
                .tmux
                .set_host_metadata(name, &plan.session.project, &plan.dir)
                .await
            {
                tracing::warn!("could not persist host metadata for {name}: {error:#}");
            }
            self.remember_host_path(name, &plan.dir).await;
        }
        if let Some(metadata) = plan.context.metadata(&plan.session) {
            self.tmux.set_reader_metadata(name, &metadata).await?;
        }
        Ok(())
    }

    /// Serialize startup with other session mutations.
    pub async fn start(self: &Arc<Self>, name: &str) -> Result<()> {
        let manager = self.clone();
        let name = name.to_owned();
        self.owned_session_operation(Box::pin(
            async move { manager.start_inner(&name, false).await },
        ))
        .await
    }

    /// Resume once under the same cancellation-safe admission as ordinary startup.
    pub async fn resume(self: &Arc<Self>, name: &str) -> Result<()> {
        let manager = self.clone();
        let name = name.to_owned();
        self.owned_session_operation(Box::pin(
            async move { manager.start_inner(&name, true).await },
        ))
        .await
    }

    /// Prepare, create, attach, then launch; unwind resources on failure.
    async fn start_inner(self: &Arc<Self>, name: &str, resume: bool) -> Result<()> {
        let terminal = self.terminal_boundary(name).write_owned().await;
        let plan = self.prepare_start(name, resume).await?;
        self.start_prepared(name, plan, terminal).await
    }

    async fn start_prepared(
        self: &Arc<Self>,
        name: &str,
        plan: StartPlan,
        terminal: tokio::sync::OwnedRwLockWriteGuard<()>,
    ) -> Result<()> {
        if let Some(launch) = &plan.launch {
            // Save before tmux receives the command so a rejected launch remains inspectable.
            if let Err(error) = launch.save(&plan.session) {
                self.cleanup_failed_start(name, plan.is_worker(), None)
                    .await;
                return Err(error.context("saving sandbox launch plan"));
            }
            tracing::info!("starting {name}:\n{}", launch.render_human());
        } else {
            tracing::info!("starting {name} (host terminal)");
        }
        let pane = match self.launch_tmux(name, &plan).await {
            Ok(pane) => pane,
            Err(error) => {
                self.cleanup_failed_start(name, plan.is_worker(), None)
                    .await;
                return Err(error);
            }
        };

        // Give the new reader a fresh run identity and activity history.
        self.clear_activity(name).await;
        let auto_resume_pending =
            !plan.role.is_host() && plan.session.auto_resume && !plan.is_worker();
        let run_id = self
            .reset_live_for_start(
                name,
                auto_resume_pending || !plan.session.initial_prompt.is_empty(),
            )
            .await;

        // Attachment must succeed before the real command can produce output.
        match self.start_reader(name, &terminal).await {
            Ok(true) => {}
            Ok(false) => {
                self.cleanup_failed_start(name, plan.is_worker(), Some(&pane))
                    .await;
                self.release_start_hold(name, run_id).await;
                return Err(anyhow!(
                    "Control reader for {name} did not attach during startup."
                ));
            }
            Err(error) => {
                self.cleanup_failed_start(name, plan.is_worker(), Some(&pane))
                    .await;
                self.release_start_hold(name, run_id).await;
                return Err(error.context(format!("starting session {name} reader")));
            }
        }
        // The launcher deletes the secrets file once it holds the descriptor.
        let secrets = plan
            .launch
            .as_ref()
            .and_then(|launch| launch.secrets.as_ref());
        let launched = match secrets.map(crate::sandbox::LaunchSecrets::write) {
            Some(Err(error)) => Err(error),
            _ => self.tmux.start_command(name, &plan.dir, &plan.argv).await,
        };
        if let Err(error) = launched {
            if let Some(secrets) = secrets {
                secrets.discard();
            }
            self.cleanup_failed_start(name, plan.is_worker(), Some(&pane))
                .await;
            self.release_start_hold(name, run_id).await;
            if !plan.role.is_host() {
                return Err(anyhow!(
                    "could not start {} session {name}",
                    if plan.is_worker() { "worker" } else { "agent" }
                ));
            }
            return Err(error.context(format!("starting session {name} command")));
        }
        if plan.launch.is_some() {
            // Publish the import capability only for a successfully launched sandbox.
            // This tmux session option preserves the capability through daemon adoption.
            if let Err(error) = self
                .tmux
                .set_option(
                    name,
                    crate::sandbox::images::MOUNT_STATE,
                    &plan.session.state_id,
                )
                .await
            {
                tracing::warn!("host image imports unavailable for {name}: {error:#}");
            }
        }
        if auto_resume_pending {
            self.queue_auto_resume(name, run_id).await;
        } else {
            self.queue_initial(name).await;
        }
        Ok(())
    }

    /// Reset the previous run before attaching a new reader; return the new run identity.
    async fn reset_live_for_start(&self, name: &str, auto_resume_pending: bool) -> u64 {
        let (title_was_cleared, run_id, replaced_reader) = {
            let mut live = self.live.write().await;
            if let Some(live) = live.get_mut(name) {
                let had_title = live.title.title().is_some();
                let replaced_reader = take_reader_for_abort(live);
                reset_process_state(live);
                live.last_change = 0;
                live.state_since = 0;
                live.input.auto_resume_pending = auto_resume_pending;
                (had_title, live.run_id, replaced_reader)
            } else {
                (false, 0, ReaderDisposition::None)
            }
        };
        finish_reader(replaced_reader);
        self.clear_latest_title(name);
        if title_was_cleared || auto_resume_pending {
            self.announce_sessions().await;
        }
        run_id
    }

    /// A failed start queues no delivery that would release its startup input hold.
    async fn release_start_hold(&self, name: &str, run_id: u64) {
        let released = {
            let mut live = self.live.write().await;
            match live.get_mut(name) {
                Some(l) if l.run_id == run_id && l.input.auto_resume_pending => {
                    l.input.auto_resume_pending = false;
                    true
                }
                _ => false,
            }
        };
        if released {
            self.announce_sessions().await;
        }
    }

    async fn revoke_failed_start_grants(&self, name: &str, worker: bool) {
        if worker {
            self.invalidate_session(name).await;
        } else if let Err(error) = self.config_authority.revoke_launch_credentials(name).await {
            tracing::error!("revoking failed launch credential for {name}: {error:#}");
        }
    }

    /// Kill a pane this start created, by its tmux identity: never a session that only
    /// shares the name.
    async fn remove_created_pane(&self, name: &str, pane: &str) {
        if let Err(cleanup) = self.tmux.kill_created(pane).await {
            tracing::warn!("could not clean up failed start {name}: {cleanup:#}");
        }
    }

    /// Remove the pane this attempt created (`pane`), launch authority, and temporary
    /// sandbox state.
    async fn cleanup_failed_start(&self, name: &str, worker: bool, pane: Option<&str>) {
        let ephemeral = self
            .live
            .read()
            .await
            .get(name)
            .filter(|live| live.role.is_temporary_agent())
            .map(|live| live.cfg.clone());
        if let Some(pane) = pane {
            self.remove_created_pane(name, pane).await;
        }
        self.revoke_failed_start_grants(name, worker).await;
        if let Some(session) = ephemeral
            && let Err(error) = crate::sandbox::remove_ephemeral_state(&session)
        {
            tracing::warn!("removing temporary private state for {name}: {error:#}");
        }
    }
}

/// Create temporary project directories and check the launch path.
pub(in crate::session) fn prepare_project_dir(project: &ProjectCfg) -> Result<String> {
    let dir = expand(&project.dir);
    if project.temp {
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("The daemon could not create project directory {dir}."))?;
    }
    if !std::path::Path::new(&dir).is_dir() {
        bail!("The working directory is not a directory: {dir}.");
    }
    if let Some(what) = crate::sandbox::refused(&dir) {
        bail!(
            "Project {:?} cannot use directory {dir}. The path overlaps a protected location: {what}.",
            project.name
        );
    }
    Ok(dir)
}

/// Prepare sandbox resources and arguments; host terminals need no sandbox plan.
async fn build_start_plan(
    cfg: &Config,
    session: &SessionCfg,
    project: &ProjectCfg,
    host: bool,
) -> Result<Option<LaunchPlan>> {
    if host {
        return Ok(None);
    }

    let plan = crate::sandbox::prepare_launch(cfg, session, project).await?;
    Ok(Some(plan))
}

#[cfg(test)]
#[path = "start_tests.rs"]
mod tests;
