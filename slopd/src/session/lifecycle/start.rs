//! Session target preparation and process startup.
//!
//! Resolve a StartPlan, create a silent tmux pane, attach its reader, then run the command.
//! The plan carries the same launch inputs through each stage and its failure cleanup.

use super::stop::{ReaderDisposition, finish_reader, reset_process_state, take_reader_for_abort};
use super::temp_dirs;
use crate::sandbox::LaunchPlan;
use crate::session::*;
use anyhow::{Context, anyhow};

/// Resolved inputs for one start attempt, including host terminals and workers.
/// LaunchPlan describes sandbox execution; this also carries tmux and session setup.
struct StartPlan {
    session: SessionCfg,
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
        let (cols, rows, role, host_path) = match self.live.read().await.get(name) {
            Some(live) => {
                if cfg.session(name).is_some()
                    && (live.role.is_host() || live.cfg.state_id != session.state_id)
                {
                    bail!(
                        "Session {name} has an incompatible live identity; reconcile it before starting."
                    );
                }
                (live.cols, live.rows, live.role, live.host_path.clone())
            }
            None => (
                Live::BOOT_COLS,
                Live::BOOT_ROWS,
                SessionRole::Agent(AgentLifetime::Durable),
                String::new(),
            ),
        };
        let dir = if role.is_host() && !host_path.trim().is_empty() {
            // The path a shell reported or reconciliation expanded: a literal one, `$` included.
            if std::path::Path::new(&host_path).is_dir() {
                temp_dirs::verify(&self.temp_root, std::path::Path::new(&host_path))?;
                host_path
            } else {
                prepare_project_dir(&project, &self.temp_root)?
            }
        } else {
            prepare_project_dir(&project, &self.temp_root)?
        };
        if !std::path::Path::new(&dir).is_dir() {
            bail!("The working directory is not a directory: {dir}.");
        }

        // A launch receives self-scoped authority. Persist it for surviving panes;
        // minting revokes every earlier credential of the name.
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

        let planned = build_start_plan(
            &cfg,
            &session,
            &project,
            role.is_host(),
            self.worktree_records(),
        )
        .await
        .and_then(|launch| {
            let argv = match &launch {
                Some(plan) => {
                    plan.check_command()?;
                    plan.lower()
                }
                None => crate::sandbox::host_argv(&cfg, &session, &project)?,
            };
            Ok((launch, argv))
        });
        let (launch, argv) = match planned {
            Ok(planned) => planned,
            Err(error) => {
                self.revoke_failed_start_credential(&session.name).await;
                return Err(error);
            }
        };

        Ok(StartPlan {
            session,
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
                &crate::tmux::PLACEHOLDER_ARGV.map(String::from),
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
        // Every pane keeps its exit status until the reader records it. Host shells need
        // it too: only a reported clean exit tells a shell the user closed apart from one
        // that was killed, and without it tmux destroys the session at once.
        self.tmux.retain_exit(name).await?;
        if plan.role.is_host() {
            if let Err(error) = self
                .tmux
                .set_host_metadata(name, &plan.session.project, &plan.dir)
                .await
            {
                tracing::warn!("could not persist host metadata for {name}: {error:#}");
            }
            self.remember_host_path(name, None, &plan.dir).await;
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
        let mut plan = self.prepare_start(name, resume).await?;
        if plan.is_worker() {
            let prepared = crate::application::worker_prompt::initial(self, &plan.session)
                .await
                .and_then(|text| {
                    if let Some(text) = text {
                        let launch = plan.launch.as_mut().context("Worker needs a sandbox")?;
                        launch.worker_prompt(text)?;
                        plan.argv = launch.lower();
                    }
                    Ok(())
                });
            if let Err(error) = prepared {
                self.revoke_failed_start_credential(name).await;
                return Err(error);
            }
        }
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
            if let Err(error) = launch.save(&plan.session).await {
                self.cleanup_failed_start(name, None).await;
                return Err(error.context("saving sandbox launch plan"));
            }
            // The full plan is in launch-plan.json and `slopctl sandbox inspect`; the journal
            // gets one line per start, and the argv only at debug.
            tracing::info!("starting {name} in its sandbox");
            tracing::debug!("launch plan for {name}: {}", launch.render_line());
        } else {
            tracing::info!("starting {name} (host terminal)");
        }
        let pane = match self.launch_tmux(name, &plan).await {
            Ok(pane) => pane,
            Err(error) => {
                self.cleanup_failed_start(name, None).await;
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
                self.abandon_started_run(name, run_id).await;
                self.cleanup_failed_start(name, Some(&pane)).await;
                return Err(anyhow!(
                    "Control reader for {name} did not attach during startup."
                ));
            }
            Err(error) => {
                self.abandon_started_run(name, run_id).await;
                self.cleanup_failed_start(name, Some(&pane)).await;
                return Err(error.context(format!("starting session {name} reader")));
            }
        }
        // The launcher deletes the secrets file once it holds the descriptor.
        let secrets = plan
            .launch
            .as_ref()
            .and_then(|launch| launch.secrets.as_ref());
        let written = match secrets {
            Some(secrets) => secrets.write().await,
            None => Ok(()),
        };
        let launched = match written {
            Err(error) => Err(error),
            Ok(()) => self.tmux.start_command(name, &plan.dir, &plan.argv).await,
        };
        if let Err(error) = launched {
            if let Some(secrets) = secrets {
                secrets.discard();
            }
            // Retire the attached reader first: it would report the killed placeholder as an
            // unrequested exit (exit notice, exit.json, worker failure) on top of this error.
            self.abandon_started_run(name, run_id).await;
            self.cleanup_failed_start(name, Some(&pane)).await;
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
            // The session metadata preserves the capability through daemon adoption.
            if let Err(error) = self
                .tmux
                .set_image_mount_state(name, &plan.session.state_id)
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
        let (run_id, replaced_reader) = {
            let mut live = self.live.write().await;
            if let Some(live) = live.get_mut(name) {
                let replaced_reader = take_reader_for_abort(live);
                reset_process_state(live);
                live.last_change = 0;
                live.state_since = 0;
                live.input.auto_resume_pending = auto_resume_pending;
                (live.run_id, replaced_reader)
            } else {
                (0, ReaderDisposition::None)
            }
        };
        finish_reader(replaced_reader);
        if auto_resume_pending {
            self.announce_sessions().await;
        }
        run_id
    }

    /// Detach this attempt's run from the row before its placeholder pane is killed: retire
    /// the reader token (so the reader's end is not taken for a process exit), abort the
    /// reader, and release the input hold, since a failed start queues no delivery.
    async fn abandon_started_run(&self, name: &str, run_id: u64) {
        let reader = {
            let mut live = self.live.write().await;
            match live.get_mut(name) {
                Some(l) if l.run_id == run_id => {
                    let reader = take_reader_for_abort(l);
                    reset_process_state(l);
                    Some(reader)
                }
                _ => None,
            }
        };
        if let Some(reader) = reader {
            finish_reader(reader);
            self.announce_sessions().await;
        }
    }

    async fn revoke_failed_start_credential(&self, name: &str) {
        if let Err(error) = self.config_authority.revoke_launch_credentials(name).await {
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
    async fn cleanup_failed_start(&self, name: &str, pane: Option<&str>) {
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
        self.revoke_failed_start_credential(name).await;
        if let Some(session) = ephemeral
            && let Err(error) = crate::sandbox::remove_ephemeral_state(&session)
        {
            tracing::warn!("removing temporary private state for {name}: {error:#}");
        }
    }
}

/// Create temporary project directories below `temp_root` and check the launch path.
pub(in crate::session) fn prepare_project_dir(
    project: &ProjectCfg,
    temp_root: &std::path::Path,
) -> Result<String> {
    let dir = project.directory();
    let path = std::path::Path::new(&dir);
    if project.temp {
        temp_dirs::open(temp_root, path)?;
    }
    if !path.is_dir() {
        bail!("The working directory is not a directory: {dir}.");
    }
    temp_dirs::verify(temp_root, path)?;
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
    worktrees: crate::worktrees::Store,
) -> Result<Option<LaunchPlan>> {
    if host {
        return Ok(None);
    }

    let plan = crate::sandbox::prepare_launch(cfg, session, project, worktrees).await?;
    Ok(Some(plan))
}

#[cfg(test)]
#[path = "start_tests.rs"]
mod tests;
