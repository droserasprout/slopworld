//! Delayed terminal input: run identity, readiness, ordered submission, and auto-resume.
//! Resolves automated Library context for prompt composition; worker/errand callers
//! supply composed text. Capture/input owns the queue and execution of admitted input.

use super::*;
use crate::session::dialogs::{AgentUi, DialogKind};
use crate::session::input::ENTER_GAP;

// Stop waiting for a startup prompt after this interval.
const READY_TIMEOUT: Duration = Duration::from_secs(30);
// A slow resume may spend the shared startup deadline; the initial prompt still gets this long.
const INITIAL_PROMPT_FLOOR: Duration = Duration::from_secs(1);
// Require a stable, nonblank screen before delivering startup input.
const SETTLE_TIME: Duration = Duration::from_millis(750);
// Let bracketed paste update the agent interface before submitting it.
const DELIVERY_ENTER_GAP: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ready {
    Settled(u64),
    // Startup continues in the background. Only Gone cancels queued typing.
    Timeout,
    Gone,
}

/// Admission can lose readiness while waiting for the session boundary.
#[derive(Debug, PartialEq, Eq)]
enum Admission {
    Submitted(u64),
    Retry,
    Gone,
    Timeout,
}

/// Submission policy belongs to the request, never to its reusable destination.
/// Startup prompts participate in title capture; later prompts use guarded agent
/// input. Scheduled prompts additionally reserve the current idle turn.
#[derive(Clone, Copy)]
enum DeliveryIntent<'a> {
    StartupPrompt(&'a str),
    Followup(&'a str),
    ScheduledPrompt(&'a str),
    AutoResume,
    ResumeSelection(u64),
}

impl DeliveryIntent<'_> {
    fn input_ready(self, target: &DeliveryTarget, live: &Live) -> bool {
        match self {
            // Pickers need not enable bracketed paste or expose a composer cursor.
            Self::ResumeSelection(after_seq) => live.seq > after_seq,
            _ => target.input_ready(live),
        }
    }

    fn requires_idle_turn(self) -> bool {
        matches!(self, Self::ScheduledPrompt(_))
    }
}

/// An owned destination for delayed input. Names alone can identify a replacement run.
#[derive(Clone)]
pub(crate) struct DeliveryTarget {
    name: String,
    identity: String,
    run_id: u64,
    requires_paste_mode: bool,
    ui: AgentUi,
}

impl DeliveryTarget {
    fn matches(&self, live: &Live) -> bool {
        live.cfg.state_id == self.identity && live.run_id == self.run_id
    }

    fn input_ready(&self, live: &Live) -> bool {
        let paste_ready = !self.requires_paste_mode
            || live
                .capture
                .emu
                .as_ref()
                .and_then(|emu| emu.lock().ok().map(|emu| emu.bracketed_paste_enabled()))
                .unwrap_or(false);
        // A quiet banner is not Codex's composer; recheck at admission after waiting on locks.
        paste_ready && self.ui.composer_ready(live.screen.as_ref()) && self.dialog(live).is_none()
    }

    /// A selection dialog takes the paste's place and Enter picks its highlighted option
    /// (Claude's trust default is "No, exit"; a permission prompt's is "Yes"). Hold input
    /// until someone answers it.
    fn dialog(&self, live: &Live) -> Option<DialogKind> {
        live.screen
            .as_ref()
            .and_then(|screen| self.ui.dialog(screen))
    }
}

/// The agent executable's file name, as the template's command line names it. A wrapper
/// (`env X=1 claude`, `npx @anthropic-ai/claude-code`) names another program and gets no
/// agent-specific readiness guard, as for Codex.
///
/// Claude and Codex are app presets, which take precedence over a shell of the same
/// name, so this resolves shells without `/etc/shells` and does no I/O under a lock.
fn agent_executable(cfg: &Config, session: &SessionCfg) -> Option<String> {
    crate::sandbox::shell_split(&cfg.command_in(session, &crate::shells::Catalog::default()))
        .ok()?
        .into_iter()
        .next()
        .and_then(|exe| {
            Path::new(&exe)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
}

fn agent_ui(cfg: &Config, live: &Live) -> AgentUi {
    if live.role.is_host() {
        return AgentUi::Other;
    }
    AgentUi::from_executable(agent_executable(cfg, &live.cfg).as_deref())
}

impl SessionRuntime {
    /// The dialog holding automated input to this session, as delivery would judge it now.
    pub(crate) async fn input_hold(&self, name: &str) -> Option<DialogKind> {
        let cfg = self.config().await;
        let live = self.live.read().await;
        let live = live.get(name).filter(|live| live.state != State::Down)?;
        agent_ui(&cfg, live).dialog(live.screen.as_ref()?)
    }

    /// [`Self::input_hold`] for the live session with this persistent identity.
    pub(crate) async fn input_hold_for_identity(&self, identity: &str) -> Option<DialogKind> {
        let name = self
            .live
            .read()
            .await
            .iter()
            .find(|(_, live)| live.cfg.state_id == identity)
            .map(|(name, _)| name.clone())?;
        self.input_hold(&name).await
    }

    /// Why a follow-up was not admitted. A dialog is named: the parent must ask the user
    /// to answer it, since sending again cannot help until then.
    async fn followup_not_ready(&self, target: &DeliveryTarget) -> anyhow::Error {
        match self.input_hold(&target.name).await {
            Some(dialog) => anyhow::anyhow!(
                "Worker is waiting on {}; follow-up was not delivered. Someone must answer it \
                 in the worker's terminal before a follow-up can reach the agent.",
                dialog.describe()
            ),
            None => anyhow::anyhow!("Worker was not ready; follow-up was not delivered."),
        }
    }

    /// Capture the destination before spawning, while the caller owns the session boundary.
    async fn delivery_target(&self, name: &str) -> Option<DeliveryTarget> {
        let cfg = self.config().await;
        let shells = crate::shells::Catalog::snapshot().await;
        self.live.read().await.get(name).map(|live| DeliveryTarget {
            name: name.to_string(),
            identity: live.cfg.state_id.clone(),
            run_id: live.run_id,
            ui: agent_ui(&cfg, live),
            requires_paste_mode: !live.role.is_host() && !cfg.runs_shell_in(&live.cfg, &shells),
        })
    }

    /// Caller holds exclusive session admission through its persisted occurrence claim.
    async fn submit_scheduled(
        self: &Arc<Self>,
        name: &str,
        identity: &str,
        text: &str,
    ) -> Result<bool> {
        anyhow::ensure!(
            !text.trim().is_empty()
                && !text
                    .chars()
                    .any(|c| c.is_control() && c != '\n' && c != '\t'),
            "Invalid scheduled Prompt text."
        );
        let Some(target) = self.delivery_target(name).await else {
            return Ok(false);
        };
        if target.identity != identity || !target.requires_paste_mode {
            return Ok(false);
        }
        {
            let live = self.live.read().await;
            if !live.get(name).is_some_and(|l| {
                l.state == State::Idle
                    && !l.role.is_host()
                    && !l.cfg.worker
                    && !l.input.auto_resume_pending
                    && target.matches(l)
            }) {
                return Ok(false);
            }
        }
        Ok(matches!(
            self.admit_delivery(
                &target,
                DeliveryIntent::ScheduledPrompt(text),
                tokio::time::Instant::now() + READY_TIMEOUT
            )
            .await,
            Admission::Submitted(_)
        ))
    }

    /// Explicit follow-ups wake the current worker without exposing raw terminal input.
    /// Reject control characters and shell destinations; readiness and the input queue retain run identity.
    pub(crate) async fn prepare_followup(&self, name: &str, text: &str) -> Result<DeliveryTarget> {
        anyhow::ensure!(!text.trim().is_empty(), "Follow-up text cannot be empty.");
        anyhow::ensure!(
            !text
                .chars()
                .any(|c| c.is_control() && c != '\n' && c != '\t'),
            "Follow-up contains terminal control characters."
        );
        let cfg = self.config().await;
        let shells = crate::shells::Catalog::snapshot().await;
        let live = self.live.read().await;
        let current = live.get(name).context("Worker is not running")?;
        let executable = crate::sandbox::shell_split(&cfg.command_in(&current.cfg, &shells))?
            .into_iter()
            .next()
            .unwrap_or_default();
        anyhow::ensure!(
            !current.role.is_host() && current.state != State::Down,
            "Follow-ups require a live agent"
        );
        anyhow::ensure!(
            !crate::sandbox::is_shell_command(&executable),
            "Follow-ups cannot be sent to shell workers"
        );
        drop(live);
        let target = self
            .delivery_target(name)
            .await
            .context("Worker is not running")?;
        anyhow::ensure!(
            target.requires_paste_mode,
            "Follow-ups cannot be sent to shell templates"
        );
        self.tmux.require_agent_input(name).await?;
        Ok(target)
    }

    /// Wait without session admission: the worker may need the API to become ready.
    pub(crate) async fn wait_followup(&self, target: &DeliveryTarget) -> Result<()> {
        match self
            .wait_ready_until(target, tokio::time::Instant::now() + READY_TIMEOUT)
            .await
        {
            Ready::Settled(_) => Ok(()),
            Ready::Timeout => Err(self.followup_not_ready(target).await),
            Ready::Gone => bail!("Worker stopped or restarted; follow-up was not delivered."),
        }
    }

    /// Caller revalidates authority and task state under exclusive admission. Do not
    /// wait again here if readiness was lost while acquiring that boundary.
    pub(crate) async fn submit_followup(
        self: &Arc<Self>,
        target: &DeliveryTarget,
        text: &str,
    ) -> Result<()> {
        match self
            .admit_delivery(
                target,
                DeliveryIntent::Followup(text),
                tokio::time::Instant::now() + READY_TIMEOUT,
            )
            .await
        {
            Admission::Submitted(_) => Ok(()),
            Admission::Gone => bail!("Worker stopped or restarted; follow-up was not delivered."),
            Admission::Retry | Admission::Timeout => Err(self.followup_not_ready(target).await),
        }
    }

    #[cfg(test)]
    async fn followup_delivery(self: &Arc<Self>, name: &str, text: &str) -> Result<()> {
        let target = self.prepare_followup(name, text).await?;
        self.wait_followup(&target).await?;
        self.submit_followup(&target, text).await
    }

    pub(crate) async fn queue_delivery(self: &Arc<Self>, name: &str, text: String) {
        // As in `deliver_initial`: text pasted into a shell would run as commands.
        if let Some(target) = self.delivery_target(name).await
            && target.requires_paste_mode
        {
            let manager = self.clone();
            tokio::spawn(async move { manager.deliver(&target, &text).await });
        }
    }

    /// Submit an already composed worker or errand prompt to its original process run.
    async fn deliver(self: &Arc<Self>, target: &DeliveryTarget, text: &str) {
        self.deliver_until(target, text, tokio::time::Instant::now() + READY_TIMEOUT)
            .await;
    }

    async fn deliver_until(
        self: &Arc<Self>,
        target: &DeliveryTarget,
        text: &str,
        deadline: tokio::time::Instant,
    ) {
        let recorded = self.record_startup_input(target, text).await;
        self.deliver_recorded(target, text, deadline, recorded)
            .await;
    }

    /// Startup text lives in this task until admitted. Record it with the pane, so a
    /// daemon that stops first can resume it ([`Self::resume_startup_input`]).
    async fn record_startup_input(&self, target: &DeliveryTarget, text: &str) -> Option<String> {
        match self.tmux.set_startup_input(&target.name, text).await {
            Ok(buffer) => Some(buffer),
            Err(error) => {
                tracing::warn!(session = %target.name, "startup input is not recoverable across a daemon restart: {error:#}");
                None
            }
        }
    }

    /// Every outcome settles the record: admitted input is never replayed, and a timed-out
    /// or ended run gets none. The paste/Enter gap after admission stays unrecorded.
    async fn deliver_recorded(
        self: &Arc<Self>,
        target: &DeliveryTarget,
        text: &str,
        deadline: tokio::time::Instant,
        recorded: Option<String>,
    ) {
        let outcome = self
            .submit_when_ready(target, DeliveryIntent::StartupPrompt(text), deadline)
            .await;
        if let Some(buffer) = recorded {
            self.tmux.clear_startup_input(&target.name, &buffer).await;
        }
        if matches!(outcome, Ready::Timeout) {
            tracing::warn!(session = %target.name, "startup input withheld: readiness timed out");
            self.fail_timed_out_delivery(target).await;
        }
    }

    /// Startup only, after adoption and before requests: resume startup text a previous
    /// daemon recorded for a surviving pane and never submitted, with a fresh deadline.
    /// Records this daemon wrote are skipped: their delivery task is still running.
    /// A previous daemon's buffers no live pane names are removed.
    pub(crate) async fn resume_startup_input(self: &Arc<Self>) {
        let names = self.live.read().await.keys().cloned().collect::<Vec<_>>();
        let mut kept = std::collections::HashSet::new();
        let mut complete = true;
        for name in names {
            let recorded = match self.tmux.startup_input(&name).await {
                Ok(Some(recorded)) => recorded,
                Ok(None) => continue,
                Err(error) => {
                    // Keep every buffer: this pane's record may be among them.
                    complete = false;
                    tracing::warn!(session = %name, "cannot read pending startup input: {error:#}");
                    continue;
                }
            };
            let (buffer, text) = recorded;
            // Autostart during reconciliation already records and delivers its own input.
            if self.tmux.owns_startup_input(&buffer) {
                continue;
            }
            kept.insert(buffer.clone());
            let Some(target) = self
                .delivery_target(&name)
                .await
                .filter(|target| target.requires_paste_mode)
            else {
                self.tmux.clear_startup_input(&name, &buffer).await;
                continue;
            };
            tracing::info!(session = %name, "resuming startup input interrupted by a daemon restart");
            let manager = self.clone();
            tokio::spawn(async move {
                let deadline = tokio::time::Instant::now() + READY_TIMEOUT;
                manager
                    .deliver_recorded(&target, &text, deadline, Some(buffer))
                    .await;
            });
        }
        if complete && let Err(error) = self.tmux.prune_startup_buffers(&kept).await {
            tracing::debug!("cannot prune startup input buffers: {error:#}");
        }
    }

    /// Readiness and admission share one deadline, including retries after capture
    /// recovery or a mode change. Once submitted, never enqueue the sequence again.
    async fn submit_when_ready(
        self: &Arc<Self>,
        target: &DeliveryTarget,
        intent: DeliveryIntent<'_>,
        deadline: tokio::time::Instant,
    ) -> Ready {
        loop {
            let seq = match self.wait_ready_for(target, intent, deadline, None).await {
                Ready::Settled(seq) => seq,
                outcome => return outcome,
            };
            match self
                .admit_settled_delivery(target, intent, deadline, Some(seq))
                .await
            {
                Admission::Submitted(seq) => return Ready::Settled(seq),
                Admission::Gone => return Ready::Gone,
                Admission::Timeout => return Ready::Timeout,
                Admission::Retry => {}
            }
        }
    }

    async fn fail_timed_out_delivery(&self, target: &DeliveryTarget) {
        self.session_read_operation(async {
            let failure = self
                .live
                .read()
                .await
                .get(&target.name)
                .filter(|live| target.matches(live))
                .and_then(|live| {
                    WorkerFailure::for_session(&live.cfg, WorkerFailureCause::DeliveryTimedOut)
                });
            if let Some(failure) = failure {
                // Worker persistence errors remain queued for maintenance.
                drop(failure.apply(self).await);
            }
        })
        .await;
    }

    /// Recheck and admit the whole sequence under one boundary. The queue consumer
    /// keeps this run's identity through delays; no stale producer can target a new queue.
    async fn admit_delivery(
        self: &Arc<Self>,
        target: &DeliveryTarget,
        intent: DeliveryIntent<'_>,
        deadline: tokio::time::Instant,
    ) -> Admission {
        self.admit_settled_delivery(target, intent, deadline, None)
            .await
    }

    async fn admit_settled_delivery(
        self: &Arc<Self>,
        target: &DeliveryTarget,
        intent: DeliveryIntent<'_>,
        deadline: tokio::time::Instant,
        settled_seq: Option<u64>,
    ) -> Admission {
        self.session_read_operation(async {
            let seq = {
                let live = self.live.read().await;
                let Some(current) = live.get(&target.name).filter(|live| target.matches(live))
                else {
                    return Admission::Gone;
                };
                if tokio::time::Instant::now() >= deadline {
                    return Admission::Timeout;
                }
                if (intent.requires_idle_turn()
                    && (current.state != State::Idle || current.input.auto_resume_pending))
                    || !intent.input_ready(target, current)
                    || settled_seq.is_some_and(|seq| seq != current.seq)
                {
                    return Admission::Retry;
                }
                current.seq
            };
            if self.ensure_paste_ready(&target.name).await.is_err() {
                return Admission::Retry;
            }
            match intent {
                DeliveryIntent::Followup(text) | DeliveryIntent::ScheduledPrompt(text) => {
                    if self.tmux.require_agent_input(&target.name).await.is_err() {
                        return Admission::Gone;
                    }
                    if intent.requires_idle_turn()
                        && let Err(outcome) = self.reserve_idle_turn(target).await
                    {
                        return outcome;
                    }
                    self.queue_input(
                        &target.name,
                        Input::AgentPaste {
                            bytes: text.as_bytes().to_vec(),
                        },
                    )
                    .await;
                    self.queue_input(&target.name, Input::Gap(DELIVERY_ENTER_GAP))
                        .await;
                    self.queue_input(&target.name, Input::AgentEnter { ui: target.ui })
                        .await;
                }
                DeliveryIntent::StartupPrompt(text) => {
                    if self.paste(&target.name, text).await.is_err() {
                        return Admission::Retry;
                    }
                    self.queue_input(&target.name, Input::Gap(DELIVERY_ENTER_GAP))
                        .await;
                    self.queue_input(
                        &target.name,
                        Input::Keys {
                            keys: vec!["Enter".into()],
                            literal: false,
                        },
                    )
                    .await;
                }
                DeliveryIntent::ResumeSelection(_) => {
                    self.queue_input(
                        &target.name,
                        Input::Keys {
                            keys: vec!["Enter".into()],
                            literal: false,
                        },
                    )
                    .await;
                }
                DeliveryIntent::AutoResume => {
                    // Auto-resume is startup control, excluded from title capture.
                    for input in auto_resume_inputs() {
                        self.queue_input(&target.name, input).await;
                    }
                }
            }
            Admission::Submitted(seq)
        })
        .await
    }

    async fn reserve_idle_turn(
        &self,
        target: &DeliveryTarget,
    ) -> std::result::Result<(), Admission> {
        let mut live = self.live.write().await;
        let Some(current) = live.get_mut(&target.name).filter(|l| target.matches(l)) else {
            return Err(Admission::Gone);
        };
        if current.state != State::Idle
            || current.input.auto_resume_pending
            || !target.input_ready(current)
        {
            return Err(Admission::Retry);
        }
        // Reserve this turn before enqueueing. Idle decay must not admit another
        // scheduled request during the paste/Enter gap.
        current.activity_at = Some(tokio::time::Instant::now());
        current.last_change = crate::clock::unix_ms();
        current.set_state(State::Working);
        Ok(())
    }

    pub(super) async fn queue_auto_resume(self: &Arc<Self>, name: &str, run_id: u64) {
        if let Some(target) = self
            .delivery_target(name)
            .await
            .filter(|target| target.run_id == run_id)
        {
            let manager = self.clone();
            tokio::spawn(async move { manager.auto_resume(&target).await });
        }
    }

    async fn auto_resume(self: &Arc<Self>, target: &DeliveryTarget) {
        self.resume_until(target, tokio::time::Instant::now() + READY_TIMEOUT)
            .await;
    }

    async fn resume_until(
        self: &Arc<Self>,
        target: &DeliveryTarget,
        deadline: tokio::time::Instant,
    ) {
        let submitted = self
            .submit_when_ready(target, DeliveryIntent::AutoResume, deadline)
            .await;
        let confirmed = match submitted {
            Ready::Settled(seq) if self.delivery_fence(target, deadline).await => {
                match self
                    .submit_when_ready(target, DeliveryIntent::ResumeSelection(seq), deadline)
                    .await
                {
                    Ready::Settled(seq) if self.delivery_fence(target, deadline).await => Some(seq),
                    _ => None,
                }
            }
            _ => None,
        };
        let restored = if let Some(seq) = confirmed {
            matches!(
                self.wait_ready_for(
                    target,
                    DeliveryIntent::StartupPrompt(""),
                    deadline,
                    Some(seq)
                )
                .await,
                Ready::Settled(_)
            )
        } else {
            false
        };
        if restored {
            // Input stays held until `finish_auto_resume`, so share the startup deadline.
            self.deliver_initial(target, deadline).await;
        } else {
            // A stale/empty picker must not leave startup input locked forever.
            // Dismiss only this run; never send Enter again or replay a prompt.
            self.session_read_operation(async {
                if matches!(submitted, Ready::Settled(_))
                    && self
                        .live
                        .read()
                        .await
                        .get(&target.name)
                        .is_some_and(|l| target.matches(l))
                {
                    self.queue_input(
                        &target.name,
                        Input::Keys {
                            keys: vec!["Escape".into()],
                            literal: false,
                        },
                    )
                    .await;
                }
            })
            .await;
            tracing::warn!(session = %target.name, "auto-resume did not reach the composer; released input (an opened picker is dismissed)");
        }
        self.finish_auto_resume(target).await;
    }

    pub(super) async fn queue_initial(self: &Arc<Self>, name: &str) {
        if let Some(target) = self.delivery_target(name).await {
            let manager = self.clone();
            tokio::spawn(async move {
                let deadline = tokio::time::Instant::now() + READY_TIMEOUT;
                manager.deliver_initial(&target, deadline).await;
                manager.finish_auto_resume(&target).await;
            });
        }
    }

    async fn deliver_initial(
        self: &Arc<Self>,
        target: &DeliveryTarget,
        deadline: tokio::time::Instant,
    ) {
        let cfg = self.config().await;
        let Some(session) = cfg
            .session(&target.name)
            .filter(|s| s.state_id == target.identity)
        else {
            return;
        };
        if session.initial_prompt.is_empty() || !target.requires_paste_mode {
            return;
        }
        let deadline = deadline.max(tokio::time::Instant::now() + INITIAL_PROMPT_FLOOR);
        if !self.delivery_fence(target, deadline).await {
            tracing::warn!(session = %target.name, "initial Library Prompt withheld: queued input did not drain before the startup deadline, or the session went away");
            return;
        }
        match self
            .prepare_automated_prompt(&cfg, session, &session.initial_prompt)
            .await
        {
            Ok(text) if !text.is_empty() => self.deliver_until(target, &text, deadline).await,
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(session = %target.name, error = %format_args!("{error:#}"), "initial Library Prompt withheld")
            }
        }
    }

    async fn prepare_automated_prompt(
        &self,
        cfg: &Config,
        session: &SessionCfg,
        prompt: &str,
    ) -> Result<String> {
        let project = self
            .project_for(cfg, session)
            .await
            .context("Prompt target has no configured project")?;
        crate::prompt::prepare_prompt(cfg, session, &project, prompt)
    }

    pub(crate) async fn submit_scheduled_prompt(
        self: &Arc<Self>,
        cfg: &Config,
        session: &SessionCfg,
        prompt: &str,
    ) -> Result<bool> {
        let text = self.prepare_automated_prompt(cfg, session, prompt).await?;
        self.submit_scheduled(&session.name, &session.state_id, &text)
            .await
    }

    async fn delivery_fence(
        self: &Arc<Self>,
        target: &DeliveryTarget,
        deadline: tokio::time::Instant,
    ) -> bool {
        let (done, received) = tokio::sync::oneshot::channel();
        self.session_read_operation(async {
            if self
                .live
                .read()
                .await
                .get(&target.name)
                .is_some_and(|l| target.matches(l))
            {
                self.queue_input(&target.name, Input::Fence(done)).await;
            }
        })
        .await;
        matches!(
            tokio::time::timeout_at(deadline, received).await,
            Ok(Ok(()))
        )
    }

    async fn finish_auto_resume(&self, target: &DeliveryTarget) {
        let changed = {
            let mut live = self.live.write().await;
            match live.get_mut(&target.name) {
                Some(l) if target.matches(l) && l.input.auto_resume_pending => {
                    l.input.auto_resume_pending = false;
                    true
                }
                _ => false,
            }
        };
        if changed {
            self.announce_sessions().await;
        }
    }

    async fn wait_ready_until(
        &self,
        target: &DeliveryTarget,
        deadline: tokio::time::Instant,
    ) -> Ready {
        self.wait_ready_for(target, DeliveryIntent::StartupPrompt(""), deadline, None)
            .await
    }

    async fn wait_ready_for(
        &self,
        target: &DeliveryTarget,
        intent: DeliveryIntent<'_>,
        deadline: tokio::time::Instant,
        after_seq: Option<u64>,
    ) -> Ready {
        let mut last_seq = u64::MAX;
        let mut still_since = None;

        loop {
            let snap = {
                let live = self.live.read().await;
                live.get(&target.name).map(|l| {
                    let printed = l
                        .screen
                        .as_ref()
                        .map(|s| s.lines.iter().any(|x| !strip_sgr(x).trim().is_empty()))
                        .unwrap_or(false);
                    let paste_mode =
                        intent.input_ready(target, l) && after_seq.is_none_or(|seq| l.seq > seq);
                    let running = l.state != State::Down || l.capture.reader_token.is_some();
                    (l.seq, printed && paste_mode, running, target.matches(l))
                })
            };
            let Some((seq, printed, running, same_run)) = snap else {
                return Ready::Gone;
            };
            if !running || !same_run {
                return Ready::Gone;
            }

            let now = tokio::time::Instant::now();
            if now >= deadline {
                return Ready::Timeout;
            }
            if !printed {
                still_since = None;
            } else if seq != last_seq || still_since.is_none() {
                last_seq = seq;
                still_since = Some(now);
            } else if still_since.is_some_and(|since| now.duration_since(since) >= SETTLE_TIME) {
                return Ready::Settled(seq);
            }

            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

fn auto_resume_inputs() -> Vec<Input> {
    vec![
        Input::Bytes(b"/resume".to_vec()),
        Input::Gap(ENTER_GAP),
        Input::Keys {
            keys: vec!["Enter".into()],
            literal: false,
        },
    ]
}

#[cfg(test)]
#[path = "delivery_tests.rs"]
mod tests;
