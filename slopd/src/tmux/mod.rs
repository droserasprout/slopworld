//! tmux session transport and recovery metadata. `server` owns startup and readiness.

mod commands;
mod control;
mod music;
mod server;
mod stream;
mod titles;

pub(crate) use stream::{AttachTimeout, Client, PaneEvent, PaneOutput, Subscription};

use std::collections::HashMap;
use std::process::Stdio;
#[cfg(test)]
use std::sync::Mutex;
use std::sync::{Arc, OnceLock};

use anyhow::{Context, Result, bail};
use tokio::process::{Child, Command};

use crate::session::State;

/// History retained by tmux and requested when attaching a terminal reader.
pub const SCROLLBACK_LINES: u32 = 10_000;

/// Private socket name, cached for the daemon lifetime.
/// `SLOPD_TMUX_SOCKET` overrides `slopworld` for isolated daemon instances.
pub fn tmux_socket() -> &'static str {
    static SOCKET: OnceLock<String> = OnceLock::new();
    SOCKET.get_or_init(|| {
        std::env::var("SLOPD_TMUX_SOCKET")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "slopworld".to_string())
    })
}

const ACTIVITY_STATE: &str = "@slopworld_state";
const ACTIVITY_SINCE: &str = "@slopworld_state_since";
const HOST_PROJECT: &str = "@slopworld_host_project";
const HOST_PATH: &str = "@slopworld_host_path";
const WORKER: &str = "@slopworld_worker";
const WORKER_PARENT: &str = "@slopworld_worker_parent";
const WORKER_TASK: &str = "@slopworld_worker_task";
const WORKER_DURABLE: &str = "@slopworld_worker_durable";
const WORKER_STATE: &str = "@slopworld_worker_state";
const TEMPORARY_AGENT_CONFIG: &str = "@slopworld_temporary_agent_config";
const AGENT_STATE: &str = "@slopworld_state_id";
const IMAGE_MOUNT_STATE: &str = "@slopworld-image-state-v1";

/// Larger pastes load through the process path's stdin instead of one control line.
const CONTROL_PASTE_LIMIT: usize = 4096;
// tmux otherwise counts newer emoji modifiers as separate wide characters (for example
// 🤝🏻 occupies four cells and 🫱🏻‍🫲🏼 six). Its emoji grapheme handling collapses the
// complete sequence to two cells when modifiers have zero width.
const EMOJI_MODIFIER_WIDTHS: &str = "U+1F3FB-U+1F3FF=0";

#[cfg(test)]
#[derive(Default)]
struct RenameTestControls {
    calls: usize,
    fail_call: usize,
    pause: Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>,
}

/// The colors terminals draw unstyled cells with, as RGB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TerminalColors {
    pub foreground: [u8; 3],
    pub background: [u8; 3],
}

/// Use a private server socket to keep daemon sessions separate from the user's tmux sessions.
#[derive(Clone)]
pub struct Tmux {
    socket: String,
    verbatim_paste: Arc<tokio::sync::OnceCell<bool>>,
    commands: Arc<commands::CommandClient>,
    terminal_colors: Arc<tokio::sync::Mutex<Option<TerminalColors>>>,
    #[cfg(test)]
    rename_test: Arc<Mutex<RenameTestControls>>,
    #[cfg(test)]
    fail_start_command: Arc<std::sync::atomic::AtomicBool>,
    #[cfg(test)]
    fail_kill: Arc<std::sync::atomic::AtomicBool>,
    #[cfg(test)]
    fail_list: Arc<std::sync::atomic::AtomicBool>,
    #[cfg(test)]
    stalled_attach: Arc<Mutex<Option<tokio::sync::oneshot::Sender<u32>>>>,
    #[cfg(test)]
    fail_attach: Arc<std::sync::atomic::AtomicBool>,
    #[cfg(test)]
    fail_option_query: Arc<Mutex<Option<String>>>,
}

#[derive(Debug, Clone)]
pub struct WorkerMetadata {
    pub session: Option<Box<crate::config::SessionCfg>>,
    pub project: Option<String>,
    pub worktree: Option<String>,
    pub parent: String,
    pub task_id: String,
    pub durable: bool,
    pub state_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostMetadata {
    pub path: Option<String>,
    pub command: Option<String>,
}

pub struct Screen {
    pub bracketed_paste: bool,
    pub mouse: MouseModes,
    pub lines: Vec<String>,
    pub cx: u16,
    pub cy: u16,
    /// Application title retained by tmux from OSC 0/2 or ESC k.
    /// The tmux server preserves the title after a daemon restart without another title update from the application.
    pub title: String,
    /// Whether the pane uses the alternate screen.
    /// Read this state from tmux to restore the emulator mode after a daemon restart.
    /// Otherwise, `alt_screen` remains false and wheel events scroll history instead of reaching the application.
    pub alt_screen: bool,
}

impl Screen {
    /// `lines` are the captured rows without the final newline; `metadata` answers `CAPTURE_FORMAT`.
    pub(crate) fn from_capture(lines: Vec<String>, metadata: &str) -> Self {
        let metadata = CaptureMetadata::parse(metadata);
        Self {
            bracketed_paste: metadata.bracketed_paste,
            mouse: metadata.mouse,
            lines,
            cx: metadata.cx,
            cy: metadata.cy,
            title: metadata.title,
            alt_screen: metadata.alt_screen,
        }
    }
}

/// Application mouse tracking and encoding retained by the surviving pane.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MouseModes {
    pub standard: bool,
    pub button: bool,
    pub all: bool,
    pub utf8: bool,
    pub sgr: bool,
}

/// Exact session target; a bare `-t name` falls back to siblings such as `name-2`.
/// `check_name` rejects `$`, which tmux still reads as an id after `=`.
fn session_target(name: &str) -> String {
    format!("={name}")
}

/// The session's current window. Pane-typed commands (`set-option`, `set-hook`) try a
/// bare name as a window first, so `:` forces the session part.
fn window_target(name: &str) -> String {
    format!("={name}:")
}

fn pane_target(name: &str) -> String {
    format!("={name}:.0")
}

impl Tmux {
    pub fn new(socket: impl Into<String>) -> Self {
        Self {
            socket: socket.into(),
            verbatim_paste: Arc::default(),
            commands: Arc::default(),
            terminal_colors: Arc::default(),
            #[cfg(test)]
            rename_test: Arc::default(),
            #[cfg(test)]
            fail_start_command: Arc::default(),
            #[cfg(test)]
            fail_kill: Arc::default(),
            #[cfg(test)]
            fail_list: Arc::default(),
            #[cfg(test)]
            stalled_attach: Arc::default(),
            #[cfg(test)]
            fail_attach: Arc::default(),
            #[cfg(test)]
            fail_option_query: Arc::default(),
        }
    }

    /// `-u` keeps the client UTF-8 without a UTF-8 locale (the sidecar sets none);
    /// otherwise tmux turns non-ASCII into `_` and breaks host metadata framing.
    fn socket_args(&self) -> [&str; 3] {
        // Test fixtures supply absolute socket paths instead of using the host's
        // default socket directory. Production keeps its named socket contract.
        #[cfg(test)]
        if std::path::Path::new(&self.socket).is_absolute() {
            return ["-u", "-S", &self.socket];
        }
        ["-u", "-L", &self.socket]
    }

    /// Make the next session listing fail as if tmux could not be run.
    #[cfg(test)]
    pub(crate) fn fail_next_list_for_test(&self) {
        self.fail_list
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    #[cfg(test)]
    pub(crate) fn fail_next_option_query_for_test(&self, option: &str) {
        *self.fail_option_query.lock().unwrap() = Some(option.to_owned());
    }

    async fn run(&self, args: &[&str]) -> Result<String> {
        #[cfg(test)]
        {
            let mut failure = self.fail_option_query.lock().unwrap();
            if args.first() == Some(&"show-options")
                && failure
                    .as_deref()
                    .is_some_and(|option| args.last() == Some(&option))
            {
                failure.take();
                bail!("injected metadata query failure");
            }
        }
        let out = Command::new("tmux")
            .args(self.socket_args())
            .args(args)
            .output()
            .await?;
        if !out.status.success() {
            bail!(
                "tmux command failed: {}",
                crate::sandbox::sanitize_diagnostic(&String::from_utf8_lossy(&out.stderr))
            );
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// Input runs on the persistent control client; a request it never started runs as
    /// its own tmux process instead.
    async fn run_input(&self, session: &str, args: &[&str]) -> Result<String> {
        let command: Vec<&[u8]> = args.iter().map(|arg| arg.as_bytes()).collect();
        match self
            .commands
            .run(&self.socket_args(), session, &[&command])
            .await
        {
            commands::Delivery::Replied(result) => result,
            commands::Delivery::NotSent => {
                self.note_input_fallback();
                self.run(args).await
            }
        }
    }

    fn note_input_fallback(&self) {
        #[cfg(test)]
        self.commands
            .test
            .fallbacks
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    /// tmux exits non-zero when the server isn't running yet, which is not an error.
    pub async fn list(&self) -> Vec<String> {
        self.list_checked().await.unwrap_or_default()
    }

    pub(crate) async fn list_checked(&self) -> Result<Vec<String>> {
        self.list_sessions("#{session_name}").await
    }

    /// One formatted line per session. A running server with no sessions confirms that
    /// a departed pane is absent; other failures, such as no server or no tmux binary,
    /// must not be used as evidence of exit.
    async fn list_sessions(&self, format: &str) -> Result<Vec<String>> {
        #[cfg(test)]
        if self
            .fail_list
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            bail!("injected tmux listing failure");
        }
        let output = Command::new("tmux")
            .args(self.socket_args())
            .args(["list-sessions", "-F", format])
            .output()
            .await?;
        if !output.status.success() {
            let error = String::from_utf8_lossy(&output.stderr);
            if error.trim() == "no sessions" {
                return Ok(Vec::new());
            }
            bail!(
                "tmux command failed: {}",
                crate::sandbox::sanitize_diagnostic(&error)
            );
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::to_string)
            .collect())
    }

    /// Best effort: a failed listing reads as absent. Decisions that would replace or
    /// revoke a running session use `exists_checked` instead.
    pub async fn exists(&self, name: &str) -> bool {
        self.list().await.iter().any(|s| s == name)
    }

    /// Whether the session is listed; an error when tmux cannot be inspected.
    pub(crate) async fn exists_checked(&self, name: &str) -> Result<bool> {
        Ok(self.list_checked().await?.iter().any(|s| s == name))
    }

    /// Session names; a stopped server runs none. Never starts a server, and an
    /// unreadable server is an error, not an empty list.
    pub(crate) async fn list_running(&self) -> Result<Vec<String>> {
        match self.list_checked().await {
            Ok(names) => Ok(names),
            Err(error) if self.server_running().await? => Err(error),
            Err(_) => Ok(Vec::new()),
        }
    }

    pub(crate) async fn running_checked(&self, name: &str) -> Result<bool> {
        Ok(self.list_running().await?.iter().any(|s| s == name))
    }

    /// Kill a session this daemon created, by the identity `spawn` returned. A session
    /// that has since exited is already gone; a reused name is never touched.
    pub(crate) async fn kill_created(&self, id: &str) -> Result<()> {
        if !self
            .list_sessions("#{session_id}")
            .await?
            .iter()
            .any(|line| line == id)
        {
            return Ok(());
        }
        self.kill_target(id).await
    }

    /// Create a detached session and return its tmux identity (`$N`), which names this
    /// session even after another one reuses its name. A failure leaves nothing behind.
    pub async fn spawn(
        &self,
        name: &str,
        dir: &str,
        cols: u16,
        rows: u16,
        argv: &[String],
        host: bool,
    ) -> Result<String> {
        // Never let `new-session` be the command that forks the server: it would land in
        // slopd's own cgroup.
        self.ensure_server().await?;

        // Again here rather than only in ensure_server, which is a no-op against a server
        // someone else already started.
        let limit = crate::tmux::SCROLLBACK_LINES.to_string();
        drop(
            self.run(&["set-option", "-g", "history-limit", &limit])
                .await,
        );

        let cols = cols.to_string();
        let rows = rows.to_string();
        let mut args: Vec<&str> = vec![
            "new-session",
            "-P",
            "-F",
            "#{session_id}",
            "-d",
            "-s",
            name,
            "-x",
            &cols,
            "-y",
            &rows,
            "-c",
            dir,
        ];
        args.push("--");
        args.extend(argv.iter().map(String::as_str));
        let created = self.run(&args).await?;
        let created = created.trim();
        if !created
            .strip_prefix('$')
            .is_some_and(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()))
        {
            // The caller reserved the name under its session boundary, so it is ours.
            let error = anyhow::anyhow!("tmux did not return the created session identity");
            if let Err(cleanup) = self.kill(name).await {
                return Err(error.context(format!("rollback failed: {cleanup:#}")));
            }
            return Err(error);
        }

        // Without this a detached pane clamps to the size of any later client. `window-size`
        // is a window option, so it wants a window target and the colon - see `resize`.
        let target = format!("{created}:");
        drop(
            self.run(&["set-option", "-w", "-t", &target, "window-size", "manual"])
                .await,
        );
        drop(
            self.run(&["set-option", "-t", created, "status", "off"])
                .await,
        );
        if let Err(error) = self
            .run(&[
                "set-option",
                "-t",
                created,
                "@slopworld_host",
                if host { "1" } else { "0" },
            ])
            .await
        {
            // Session IDs cannot follow a name reused while this command was in flight.
            if let Err(cleanup) = self.kill_target(created).await {
                return Err(error.context(format!(
                    "created tmux session {created}; rollback failed: {cleanup:#}"
                )));
            }
            return Err(error);
        }
        Ok(created.to_owned())
    }

    /// Replace the silent startup process only after the control reader is ready. The pane
    /// identity and negotiated size survive, so its first output reaches the same reader.
    pub async fn start_command(&self, name: &str, dir: &str, argv: &[String]) -> Result<()> {
        #[cfg(test)]
        if self
            .fail_start_command
            .swap(false, std::sync::atomic::Ordering::Relaxed)
        {
            bail!("injected command launch failure: secret-worker-token");
        }
        let target = pane_target(name);
        let mut args = vec!["respawn-pane", "-k", "-t", &target, "-c", dir, "--"];
        args.extend(argv.iter().map(String::as_str));
        self.run(&args).await?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn fail_next_start_command_for_test(&self) {
        self.fail_start_command
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// Keep process status and terminal output until the reader records the exit.
    /// Detaching readers on pane death wakes their control streams without a timer.
    pub(crate) async fn retain_exit(&self, name: &str) -> Result<()> {
        let target = pane_target(name);
        self.run(&["set-option", "-p", "-t", &target, "remain-on-exit", "on"])
            .await?;
        // Session IDs survive rename; a saved name would leave the renamed
        // pane's readers attached after process exit.
        let id = self
            .run(&["display-message", "-p", "-t", &target, "#{session_id}"])
            .await?;
        let hook = format!("detach-client -s {}", id.trim());
        self.run(&["set-hook", "-t", &window_target(name), "pane-died", &hook])
            .await?;
        Ok(())
    }

    /// A live pane is distinct from a disconnected capture client.
    pub(crate) async fn pane_exit(&self, name: &str) -> Result<Option<String>> {
        let target = pane_target(name);
        let value = self
            .run(&[
                "display-message",
                "-p",
                "-t",
                &target,
                "#{pane_dead}|#{pane_dead_status}|#{pane_dead_signal}",
            ])
            .await?;
        let mut fields = value.trim().split('|');
        match fields.next() {
            Some("0") => return Ok(None),
            Some("1") => {}
            // display-message can succeed with empty fields for a missing target.
            // Exit handling confirms absence with a checked session listing.
            _ => bail!("tmux returned no pane status for {name}"),
        }
        let status = fields.next().unwrap_or("");
        let signal = fields.next().unwrap_or("");
        Ok(Some(format!("exit status {status}, signal {signal}")))
    }

    /// Whether a `pane_exit` reason is the program ending by itself: an exit status and
    /// no signal. A hangup at logout or shutdown arrives as a signal.
    /// The process exited with status 0 and no signal, as an agent the user quit does.
    pub(crate) fn exited_cleanly(reason: &str) -> bool {
        reason == "exit status 0, signal "
    }

    pub(crate) fn exited_by_itself(reason: &str) -> bool {
        reason
            .strip_prefix("exit status ")
            .and_then(|rest| rest.split_once(", signal "))
            .is_some_and(|(status, signal)| !status.is_empty() && signal.is_empty())
    }

    /// The tmux server can continue after slopd stops.
    /// Keep the host flag in a private session option to distinguish host shells from agents during adoption.
    pub async fn is_host(&self, name: &str) -> bool {
        self.run(&[
            "show-options",
            "-qv",
            "-t",
            &window_target(name),
            "@slopworld_host",
        ])
        .await
        .is_ok_and(|value| value.trim() == "1")
    }

    /// Store each host tab's project and last known directory on the tmux server.
    /// The configuration copy supports recovery after a machine restart.
    /// These tmux options take precedence while the server continues across daemon deployment.
    /// Adoption uses them to restore shell directory changes.
    pub async fn set_host_metadata(&self, name: &str, project: &str, path: &str) -> Result<()> {
        self.run(&[
            "set-option",
            "-t",
            &window_target(name),
            HOST_PROJECT,
            project,
        ])
        .await?;
        self.run(&["set-option", "-t", &window_target(name), HOST_PATH, path])
            .await?;
        Ok(())
    }

    pub async fn host_metadata(&self, name: &str) -> Option<(String, String)> {
        let project = self.option(name, HOST_PROJECT).await?;
        let path = self.option(name, HOST_PATH).await?;
        Some((project, path))
    }

    /// Task-owned worker identity survives a daemon redeploy with the tmux session.
    pub async fn set_worker_metadata(
        &self,
        name: &str,
        parent: &str,
        task_id: &str,
        durable: bool,
        state_id: &str,
    ) -> Result<()> {
        self.run(&["set-option", "-t", &window_target(name), WORKER, "1"])
            .await?;
        self.run(&[
            "set-option",
            "-t",
            &window_target(name),
            WORKER_PARENT,
            parent,
        ])
        .await?;
        self.run(&[
            "set-option",
            "-t",
            &window_target(name),
            WORKER_TASK,
            task_id,
        ])
        .await?;
        self.run(&[
            "set-option",
            "-t",
            &window_target(name),
            WORKER_DURABLE,
            if durable { "1" } else { "0" },
        ])
        .await?;
        self.run(&[
            "set-option",
            "-t",
            &window_target(name),
            WORKER_STATE,
            state_id,
        ])
        .await?;
        Ok(())
    }

    pub async fn set_worker_worktree(
        &self,
        name: &str,
        project: &str,
        worktree: &str,
    ) -> Result<()> {
        self.run(&[
            "set-option",
            "-t",
            &window_target(name),
            "@slopworld-worker-project",
            project,
        ])
        .await?;
        self.run(&[
            "set-option",
            "-t",
            &window_target(name),
            "@slopworld-worker-worktree",
            worktree,
        ])
        .await?;
        Ok(())
    }

    pub async fn set_worker_config(
        &self,
        name: &str,
        session: &crate::config::SessionCfg,
    ) -> Result<()> {
        // SessionCfg serialization excludes per-run worker credentials.
        let value = serde_json::to_string(session)?;
        self.run(&[
            "set-option",
            "-t",
            &window_target(name),
            "@slopworld-worker-config",
            &value,
        ])
        .await?;
        Ok(())
    }

    /// Missing worker markers permit other recovery roles. Query failures must
    /// propagate: they cannot authorize fallback to a host or partial identity.
    pub async fn worker_metadata(&self, name: &str) -> Result<Option<WorkerMetadata>> {
        if self.query_option(name, WORKER).await?.as_deref() != Some("1") {
            return Ok(None);
        }
        Ok(Some(WorkerMetadata {
            session: self
                .query_option(name, "@slopworld-worker-config")
                .await?
                .and_then(|value| serde_json::from_str(&value).ok()),
            project: self.query_option(name, "@slopworld-worker-project").await?,
            worktree: self
                .query_option(name, "@slopworld-worker-worktree")
                .await?,
            parent: self
                .query_option(name, WORKER_PARENT)
                .await?
                .unwrap_or_default(),
            task_id: self
                .query_option(name, WORKER_TASK)
                .await?
                .unwrap_or_default(),
            durable: self.query_option(name, WORKER_DURABLE).await?.as_deref() == Some("1"),
            state_id: self.query_option(name, WORKER_STATE).await?,
        }))
    }

    /// The durable agent identity a pane was launched for; adoption checks it.
    pub(crate) async fn set_agent_state_id(&self, name: &str, state_id: &str) -> Result<()> {
        self.set_option(name, AGENT_STATE, state_id).await
    }

    pub(crate) async fn agent_state_id(&self, name: &str) -> Result<Option<String>> {
        self.query_option(name, AGENT_STATE).await
    }

    pub(crate) async fn set_temporary_agent_config(
        &self,
        name: &str,
        session: &crate::config::SessionCfg,
    ) -> Result<()> {
        let value = serde_json::to_string(session)?;
        self.set_option(name, TEMPORARY_AGENT_CONFIG, &value).await
    }

    pub(crate) async fn temporary_agent_config(
        &self,
        name: &str,
    ) -> Result<Option<crate::config::SessionCfg>> {
        // Missing metadata permits resolution through worker, host, reader, or saved
        // session state. A failed query cannot authorize any adoption decision.
        self.query_option(name, TEMPORARY_AGENT_CONFIG)
            .await?
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .transpose()
    }

    /// The process tmux created for pane zero. A missing pane is a live-state observation, not a
    /// successful launch, so callers keep the saved plan and report the observation as unknown.
    /// Follow-up input must never be consumed by a shell after an agent exits.
    pub(crate) async fn require_agent_input(&self, name: &str) -> Result<()> {
        let target = pane_target(name);
        let value = self
            .run(&[
                "display-message",
                "-p",
                "-t",
                &target,
                "#{pane_dead}|#{pane_current_command}",
            ])
            .await?;
        anyhow::ensure!(
            agent_input_active(&value),
            "Worker is not running an interactive agent; follow-up withheld"
        );
        Ok(())
    }

    pub async fn pane_pid(&self, name: &str) -> Option<u32> {
        self.run(&[
            "display-message",
            "-p",
            "-t",
            &pane_target(name),
            "#{pane_pid}",
        ])
        .await
        .ok()
        .and_then(|value| value.trim().parse().ok())
    }

    /// Batch the same panes targeted by `name:.0`: pane zero of each session's current
    /// window. Other panes/windows must never overwrite the managed terminal's cwd.
    pub async fn current_host_metadata_all(&self) -> Result<HashMap<String, HostMetadata>> {
        let format = "#{n:session_name}:#{session_name}#{n:pane_current_path}:#{pane_current_path}#{n:pane_current_command}:#{pane_current_command}";
        let output = self
            .run(&[
                "list-panes",
                "-a",
                "-f",
                "#{&&:#{window_active},#{==:#{pane_index},0}}",
                "-F",
                format,
            ])
            .await?;
        parse_host_metadata_rows(&output)
            .ok_or_else(|| anyhow::anyhow!("invalid tmux host metadata framing"))
    }

    pub async fn current_path(&self, name: &str) -> Option<String> {
        let target = pane_target(name);
        // tmux cannot always inspect the cwd of a sandboxed pane whose immediate
        // process is pasta/bwrap. The launch directory is still useful for links
        // printed by agents started at the project root.
        for format in ["#{pane_current_path}", "#{pane_start_path}"] {
            if let Some(path) = self
                .run(&["display-message", "-p", "-t", &target, format])
                .await
                .ok()
                .map(|path| path.trim().to_string())
                .filter(|path| !path.is_empty())
            {
                return Some(path);
            }
        }
        None
    }

    /// Record the sandbox state whose image mount this session's process was launched with.
    pub(crate) async fn set_image_mount_state(&self, name: &str, state_id: &str) -> Result<()> {
        self.set_option(name, IMAGE_MOUNT_STATE, state_id).await
    }

    pub(crate) async fn image_mount_state(&self, name: &str) -> Option<String> {
        self.option(name, IMAGE_MOUNT_STATE).await
    }

    /// Store a raw option, so tests can plant values the typed setters never write.
    #[cfg(test)]
    pub(crate) async fn set_option_for_test(
        &self,
        name: &str,
        option: &str,
        value: &str,
    ) -> Result<()> {
        self.set_option(name, option, value).await
    }

    async fn set_option(&self, name: &str, option: &str, value: &str) -> Result<()> {
        self.run(&["set-option", "-t", &window_target(name), option, value])
            .await?;
        Ok(())
    }

    async fn query_option(&self, name: &str, option: &str) -> Result<Option<String>> {
        let value = self
            .run(&["show-options", "-qv", "-t", &window_target(name), option])
            .await?;
        let value = value.trim();
        Ok((!value.is_empty()).then(|| value.to_owned()))
    }

    async fn option(&self, name: &str, option: &str) -> Option<String> {
        self.query_option(name, option).await.ok().flatten()
    }

    /// State ages live on the tmux server as well as in slopd's fallback file cache. The
    /// server is the durable owner for a pane that survives a daemon redeploy, just like the
    /// host marker and the pane title.
    pub async fn activity(&self, name: &str) -> Option<(State, u64)> {
        let state = self
            .run(&[
                "show-options",
                "-qv",
                "-t",
                &window_target(name),
                ACTIVITY_STATE,
            ])
            .await
            .ok()?
            .trim()
            .to_string();
        let state = match state.as_str() {
            "working" => State::Working,
            "idle" => State::Idle,
            _ => return None,
        };
        let since = self
            .run(&[
                "show-options",
                "-qv",
                "-t",
                &window_target(name),
                ACTIVITY_SINCE,
            ])
            .await
            .ok()?
            .trim()
            .parse()
            .ok()?;
        Some((state, since))
    }

    pub async fn set_activity(&self, name: &str, state: State, since: u64) -> Result<()> {
        let state = match state {
            State::Working => "working",
            State::Idle => "idle",
            State::Down => return self.clear_activity(name).await,
        };
        let since = since.to_string();
        self.run(&[
            "set-option",
            "-t",
            &window_target(name),
            ACTIVITY_STATE,
            state,
        ])
        .await?;
        self.run(&[
            "set-option",
            "-t",
            &window_target(name),
            ACTIVITY_SINCE,
            &since,
        ])
        .await?;
        Ok(())
    }

    pub async fn clear_activity(&self, name: &str) -> Result<()> {
        let state = self
            .run(&[
                "set-option",
                "-uq",
                "-t",
                &window_target(name),
                ACTIVITY_STATE,
            ])
            .await;
        let since = self
            .run(&[
                "set-option",
                "-uq",
                "-t",
                &window_target(name),
                ACTIVITY_SINCE,
            ])
            .await;
        match (state, since) {
            (Ok(_), Ok(_)) => Ok(()),
            (Err(error), Ok(_)) | (Ok(_), Err(error)) => Err(error),
            (Err(error), Err(second)) => {
                Err(error.context(format!("both activity removals failed: {second:#}")))
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn fail_next_kill_for_test(&self) {
        self.fail_kill
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    #[cfg(test)]
    pub(crate) fn stall_next_attach_for_test(&self) -> tokio::sync::oneshot::Receiver<u32> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        *self.stalled_attach.lock().unwrap() = Some(tx);
        rx
    }

    #[cfg(test)]
    pub(crate) fn fail_next_attach_for_test(&self) {
        self.fail_attach
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    pub async fn kill(&self, name: &str) -> Result<()> {
        #[cfg(test)]
        anyhow::ensure!(
            !self
                .fail_kill
                .swap(false, std::sync::atomic::Ordering::SeqCst),
            "injected tmux kill failure"
        );
        self.kill_target(&session_target(name)).await
    }

    async fn kill_target(&self, target: &str) -> Result<()> {
        self.run(&["kill-session", "-t", target]).await?;
        Ok(())
    }

    pub async fn rename(&self, old: &str, new: &str) -> Result<()> {
        #[cfg(test)]
        {
            let mut controls = self.rename_test.lock().unwrap();
            controls.calls += 1;
            let call = controls.calls;
            if controls.fail_call == call {
                bail!("injected tmux rename failure on call {call}");
            }
        }
        self.run(&["rename-session", "-t", &session_target(old), new])
            .await?;
        #[cfg(test)]
        {
            let pause = self.rename_test.lock().unwrap().pause.take();
            if let Some((started, release)) = pause {
                started.notify_one();
                release.notified().await;
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn fail_rename_call_for_test(&self, call: usize) {
        self.rename_test.lock().unwrap().fail_call = call;
    }

    #[cfg(test)]
    pub(crate) fn pause_after_rename_for_test(
        &self,
    ) -> (Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>) {
        let started = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        self.rename_test.lock().unwrap().pause = Some((started.clone(), release.clone()));
        (started, release)
    }

    /// `-e` preserves SGR escape sequences.
    /// Capture tmux scrollback to restore history that the emulator loses during a daemon restart.
    pub async fn capture(&self, name: &str, history: u32) -> Result<Screen> {
        let target = pane_target(name);
        let start = format!("-{history}");
        let mut args: Vec<&str> = vec!["capture-pane", "-p", "-e", "-t", &target];
        if history > 0 {
            args.extend(["-S", start.as_str()]);
        }
        let body = self.run(&args).await?;
        let pos = self
            .run(&[
                "display-message",
                "-p",
                "-t",
                &target,
                titles::CAPTURE_FORMAT,
            ])
            .await
            .unwrap_or_default();

        // Drop the trailing newline to avoid an extra row shifting content above the cursor.
        let body = body.strip_suffix('\n').unwrap_or(&body);
        Ok(Screen::from_capture(
            body.split('\n').map(str::to_string).collect(),
            &pos,
        ))
    }

    /// The same snapshot as `capture`, as one control-client command line. Its two reply
    /// blocks (rows, then `display-message` metadata) feed `Screen::from_capture`.
    fn capture_command(name: &str, history: u32) -> String {
        // tmux parses single quotes like a shell; `'\''` keeps a quote in the name.
        let quote = |text: &str| format!("'{}'", text.replace('\'', r"'\''"));
        let target = quote(&pane_target(name));
        let start = if history > 0 {
            format!(" -S -{history}")
        } else {
            String::new()
        };
        format!(
            "capture-pane -p -e -t {target}{start} ; display-message -p -t {target} {}\n",
            quote(titles::CAPTURE_FORMAT)
        )
    }

    /// Use a PTY so the control client's standard streams pass `isatty`.
    /// tmux detaches clients whose streams are not terminals, which would make live sessions appear stopped.
    /// Return the child to keep the connection active. `kill_on_drop` terminates it with the reader task.
    fn control_attach(&self, name: &str, cols: u16, rows: u16) -> Result<(Child, std::fs::File)> {
        #[cfg(test)]
        anyhow::ensure!(
            !self
                .fail_attach
                .swap(false, std::sync::atomic::Ordering::SeqCst),
            "injected control attach failure with secret arguments"
        );
        use nix::pty::{Winsize, openpty};

        let ws = Winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let pty = openpty(Some(&ws), None)?;

        let mut command = Command::new("tmux");
        command
            .args(self.socket_args())
            .args(["-C", "attach", "-t", &session_target(name)]);
        // A real child retaining the PTY exercises timeout cleanup and reaping.
        #[cfg(test)]
        let stalled = self
            .stalled_attach
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        #[cfg(test)]
        if stalled.is_some() {
            command = Command::new("sleep");
            command.arg("60");
        }
        let child = command
            .stdin(Stdio::from(pty.slave.try_clone()?))
            .stdout(Stdio::from(pty.slave.try_clone()?))
            .stderr(Stdio::from(pty.slave))
            .kill_on_drop(true)
            .spawn()?;

        #[cfg(test)]
        if let Some(started) = stalled {
            started
                .send(child.id().context("stalled control child has no PID")?)
                .map_err(|pid| {
                    anyhow::anyhow!("stalled control test receiver dropped for child {pid}")
                })?;
        }
        Ok((child, std::fs::File::from(pty.master)))
    }

    /// Exact window target: tmux matches window names first, and every sandboxed
    /// window is named `bwrap`.
    pub async fn resize(&self, name: &str, cols: u16, rows: u16) -> Result<()> {
        let target = window_target(name);
        let cols = cols.to_string();
        let rows = rows.to_string();
        self.run(&["resize-window", "-t", &target, "-x", &cols, "-y", &rows])
            .await?;
        Ok(())
    }

    /// Read the terminal size that tmux preserves after the daemon stops.
    pub async fn size(&self, name: &str) -> Option<(u16, u16)> {
        let target = window_target(name);
        let out = self
            .run(&[
                "display-message",
                "-p",
                "-t",
                &target,
                "#{window_width} #{window_height}",
            ])
            .await
            .ok()?;
        let mut it = out.split_whitespace();
        let cols = it.next()?.parse().ok()?;
        let rows = it.next()?.parse().ok()?;
        Some((cols, rows))
    }

    /// Report whether the pane's application is on the alternate screen.
    pub async fn alternate_on(&self, name: &str) -> Option<bool> {
        let target = pane_target(name);
        let out = self
            .run(&["display-message", "-p", "-t", &target, "#{alternate_on}"])
            .await
            .ok()?;
        Some(out.trim() == "1")
    }

    /// `keys` are tmux key names (Enter, C-c, Up) or literal text when `literal`.
    pub async fn send_keys(&self, name: &str, keys: &[String], literal: bool) -> Result<()> {
        if literal {
            // Keep text out of tmux's argv parser: even after `--`, a trailing
            // semicolon can start another command. Do not add paste-mode markers
            // to ordinary key input, even when the application enables them.
            let text = keys.concat();
            if text.is_empty() {
                return Ok(());
            }
            return self.paste_buffer(name, text.as_bytes(), false).await;
        }
        // Validate the whole batch before sending anything. tmux recognizes
        // trailing semicolons (including `;` and `;;`) before parsing key names.
        if keys.iter().any(|key| key.ends_with(';')) {
            bail!("tmux key names must not end with a semicolon");
        }
        let target = pane_target(name);
        let shift_enter = if keys.iter().any(|key| key == "S-Enter") {
            // Non-UTF-8 tmux clients sanitize embedded newlines to underscores.
            // Use a printable separator; the key mode cannot contain a colon.
            let mode = self
                .run_input(
                    name,
                    &[
                        "display-message",
                        "-p",
                        "-t",
                        &target,
                        "#{pane_key_mode}:#{pane_current_command}",
                    ],
                )
                .await?;
            let (mode, command) = mode
                .trim_end_matches('\n')
                .split_once(':')
                .context("tmux Shift+Enter foreground metadata")?;
            shift_enter_key(mode, command)
        } else {
            "S-Enter"
        };
        let mut args: Vec<&str> = vec!["send-keys", "-t", &target, "--"];
        args.extend(keys.iter().map(|key| {
            if key == "S-Enter" {
                shift_enter
            } else {
                key.as_str()
            }
        }));
        self.run_input(name, &args).await?;
        Ok(())
    }

    /// `send-keys -H` is hex, so mouse reports and escape sequences reach the app
    /// verbatim.
    pub async fn send_bytes(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let target = pane_target(name);
        let hexes: Vec<String> = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let mut args: Vec<&str> = vec!["send-keys", "-t", &target, "-H"];
        args.extend(hexes.iter().map(String::as_str));
        self.run_input(name, &args).await?;
        Ok(())
    }

    /// Use a separate tmux buffer for each session's large payloads.
    /// Measured with a raw-mode reader on tmux 3.7c: `send-keys -t probe:.0 -H`
    /// delivered 996 bytes; 997 delivered none and failed with "command too long".
    /// Load from stdin and paste in one ordered tmux command list. Paste with `-r`
    /// to preserve newlines. Delete the buffer after use.
    ///
    /// Bracketed paste mode groups a large paste into one terminal event.
    /// This prevents Codex from splitting the paste when PTY reads pause.
    pub async fn paste_bytes(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let _perf = crate::perf::timer("input-paste-tmux");
        self.paste_buffer(name, bytes, true).await
    }

    async fn paste_buffer(&self, name: &str, bytes: &[u8], bracketed: bool) -> Result<()> {
        use tokio::io::AsyncWriteExt;

        // tmux 3.8 escapes control bytes by default; older servers paste them raw.
        // Query the connected server's command contract rather than the client version.
        let verbatim = self
            .verbatim_paste
            .get_or_try_init(|| async {
                let commands = self.run(&["list-commands"]).await?;
                Ok::<bool, anyhow::Error>(paste_supports_verbatim(&commands))
            })
            .await?;
        let buf = format!("slopworld-{name}");
        let target = pane_target(name);
        let flags: &[&str] = match (*verbatim, bracketed) {
            (true, true) => &["-S", "-p"],
            (true, false) => &["-S"],
            (false, true) => &["-p"],
            (false, false) => &[],
        };
        let mut paste = vec!["paste-buffer", "-d", "-r", "-b", &buf, "-t", &target];
        paste.extend(flags);
        // Typed text is small; larger pastes stream through stdin below.
        if !bytes.is_empty() && bytes.len() <= CONTROL_PASTE_LIMIT {
            let set: &[&[u8]] = &[b"set-buffer", b"-b", buf.as_bytes(), b"--", bytes];
            let paste: Vec<&[u8]> = paste.iter().map(|arg| arg.as_bytes()).collect();
            match self
                .commands
                .run(&self.socket_args(), name, &[set, &paste])
                .await
            {
                commands::Delivery::Replied(result) => return result.map(drop),
                commands::Delivery::NotSent => self.note_input_fallback(),
            }
        }
        let mut child = Command::new("tmux")
            .args(self.socket_args())
            .args(["load-buffer", "-b", buf.as_str(), "-"])
            .arg(";")
            .args(&paste)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;

        // Close stdin before waiting. tmux waits for EOF, so an open stream would block completion.
        {
            let mut stdin = child.stdin.take().context("load-buffer stdin")?;
            stdin.write_all(bytes).await?;
            stdin.shutdown().await?;
        }
        let out = child.wait_with_output().await?;
        if !out.status.success() {
            bail!(
                "tmux paste failed: {}",
                crate::sandbox::sanitize_diagnostic(&String::from_utf8_lossy(&out.stderr))
            );
        }
        Ok(())
    }
}

fn shift_enter_key(mode: &str, command: &str) -> &'static str {
    match mode {
        // Honor the format requested by an application, including an enhanced shell.
        "Ext 1" | "Ext 2" => "S-Enter",
        "VT10x" if crate::sandbox::is_shell_command(command) => "Enter",
        // Legacy agents accept CSI-u without negotiating it. In particular, sandboxed
        // agents cannot probe the host tmux socket. Keep their multiline input working.
        // This constant is safe in tmux argv: it cannot end a command with a semicolon.
        _ => "\x1b[13;2u",
    }
}

fn paste_supports_verbatim(commands: &str) -> bool {
    commands
        .lines()
        .find(|line| line.starts_with("paste-buffer "))
        .is_some_and(|line| {
            line.split_whitespace()
                .any(|word| word.starts_with("[-") && word.contains('S'))
        })
}

#[derive(Debug, Default, PartialEq, Eq)]
struct CaptureMetadata {
    bracketed_paste: bool,
    cx: u16,
    cy: u16,
    alt_screen: bool,
    mouse: MouseModes,
    title: String,
}

impl CaptureMetadata {
    /// Preserve title spaces; missing or malformed fields use startup defaults.
    fn parse(response: &str) -> Self {
        let mut fields = response.splitn(10, ' ');
        Self {
            bracketed_paste: fields.next().is_some_and(|v| v.trim_end() == "1"),
            cx: fields
                .next()
                .and_then(|v| v.trim_end().parse().ok())
                .unwrap_or(0),
            cy: fields
                .next()
                .and_then(|v| v.trim_end().parse().ok())
                .unwrap_or(0),
            alt_screen: fields.next().is_some_and(|v| v.trim_end() == "1"),
            mouse: MouseModes {
                standard: fields.next().is_some_and(|v| v.trim_end() == "1"),
                button: fields.next().is_some_and(|v| v.trim_end() == "1"),
                all: fields.next().is_some_and(|v| v.trim_end() == "1"),
                utf8: fields.next().is_some_and(|v| v.trim_end() == "1"),
                sgr: fields.next().is_some_and(|v| v.trim_end() == "1"),
            },
            title: clean_title(fields.next().unwrap_or("")),
        }
    }
}

/// Strip controls so restored titles cannot inject escape sequences. tmux takes any APC
/// string as a pane title, so a Kitty graphics command such as Claude Code's support query
/// (ESC _ Gi=31,a=q;AAAA ESC \) lands there too; that is no title. The live stream's own
/// title replaces it at the application's next title update.
fn clean_title(s: &str) -> String {
    let title = crate::emu::clean_title(s, 512);
    if is_graphics_command(&title) {
        return String::new();
    }
    title
}

/// `G`, one key letter and `=`, with no spaces anywhere: base64 payloads carry none.
fn is_graphics_command(title: &str) -> bool {
    let mut bytes = title.bytes();
    bytes.next() == Some(b'G')
        && bytes.next().is_some_and(|b| b.is_ascii_alphabetic())
        && bytes.next() == Some(b'=')
        && !title.contains(char::is_whitespace)
}

fn parse_host_metadata_rows(mut output: &str) -> Option<HashMap<String, HostMetadata>> {
    let mut rows = HashMap::new();
    while !output.is_empty() {
        let (name, rest) = parse_length_framed_field(output)?;
        let name = name?;
        let (path, rest) = parse_length_framed_field(rest)?;
        let (command, rest) = parse_length_framed_field(rest)?;
        if rest.is_empty() {
            output = rest;
        } else {
            output = rest.strip_prefix('\n')?;
        }
        if path.is_some() || command.is_some() {
            rows.insert(name, HostMetadata { path, command });
        }
    }
    Some(rows)
}

/// tmux's `n:` format modifier reports a field's byte length. Framing values by that length
/// keeps tabs, newlines and colons inside either value from changing where the next field starts.
fn parse_length_framed_field(input: &str) -> Option<(Option<String>, &str)> {
    let colon = input.find(':')?;
    let length = input.get(..colon)?.parse::<usize>().ok()?;
    let value_start = colon + 1;
    let value_end = value_start.checked_add(length)?;
    let value = input.get(value_start..value_end)?;
    let rest = input.get(value_end..)?;
    let value = (!value.is_empty()).then(|| value.to_string());
    Some((value, rest))
}

#[cfg(test)]
mod tests;

fn agent_input_active(value: &str) -> bool {
    value.trim().split_once('|').is_some_and(|(dead, command)| {
        dead == "0" && !command.is_empty() && !crate::sandbox::is_shell_command(command)
    })
}
