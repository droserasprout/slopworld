//! Per-session metadata kept in tmux user options, so it survives a daemon restart with
//! the pane. Option names are read back from panes an older daemon launched: never rename
//! one. `music` and `titles` own their own options.

use anyhow::{Context, Result};

use super::{Tmux, literal, window_target};
use crate::config::SessionCfg;
use crate::session::State;

const ACTIVITY_STATE: &str = "@slopworld_state";
const ACTIVITY_SINCE: &str = "@slopworld_state_since";
pub(super) const HOST: &str = "@slopworld_host";
const HOST_PROJECT: &str = "@slopworld_host_project";
const HOST_PATH: &str = "@slopworld_host_path";
const WORKER: &str = "@slopworld_worker";
const WORKER_PARENT: &str = "@slopworld_worker_parent";
const WORKER_TASK: &str = "@slopworld_worker_task";
const WORKER_DURABLE: &str = "@slopworld_worker_durable";
const WORKER_STATE: &str = "@slopworld_worker_state";
const WORKER_PROJECT: &str = "@slopworld-worker-project";
const WORKER_WORKTREE: &str = "@slopworld-worker-worktree";
const WORKER_CONFIG: &str = "@slopworld-worker-config";
const TEMPORARY_AGENT_CONFIG: &str = "@slopworld_temporary_agent_config";
const AGENT_STATE: &str = "@slopworld_state_id";
const IMAGE_MOUNT_STATE: &str = "@slopworld-image-state-v1";
const STARTUP_INPUT: &str = "@slopworld_startup_input";
const STARTUP_BUFFER_PREFIX: &str = "slopworld-startup-";

#[derive(Debug, Clone)]
pub struct WorkerMetadata {
    pub session: Option<Box<SessionCfg>>,
    pub project: Option<String>,
    pub worktree: Option<String>,
    pub parent: String,
    pub task_id: String,
    pub durable: bool,
    pub state_id: Option<String>,
}

// Host shells and their recovery metadata.
impl Tmux {
    /// Whether the pane was launched as a host shell rather than an agent. Adoption
    /// decides a pane's role from this, so a failed query must not read as "agent".
    pub async fn is_host(&self, name: &str) -> Result<bool> {
        Ok(self.query_option(name, HOST).await?.as_deref() == Some("1"))
    }

    /// Store each host tab's project and last known directory on the tmux server.
    /// The configuration copy supports recovery after a machine restart.
    /// These tmux options take precedence while the server continues across daemon deployment.
    /// Adoption uses them to restore shell directory changes.
    pub async fn set_host_metadata(&self, name: &str, project: &str, path: &str) -> Result<()> {
        self.set_options(name, &[(HOST_PROJECT, project), (HOST_PATH, path)])
            .await
    }

    pub async fn host_metadata(&self, name: &str) -> Option<(String, String)> {
        let project = self.option(name, HOST_PROJECT).await?;
        let path = self.option(name, HOST_PATH).await?;
        Some((project, path))
    }
}

// Agent and worker identity.
impl Tmux {
    /// Task-owned worker identity survives a daemon redeploy with the tmux session.
    pub async fn set_worker_metadata(
        &self,
        name: &str,
        parent: &str,
        task_id: &str,
        durable: bool,
        state_id: &str,
    ) -> Result<()> {
        // The marker comes first: a pane left with it alone is refused, never adopted
        // under another role.
        self.set_options(
            name,
            &[
                (WORKER, "1"),
                (WORKER_PARENT, parent),
                (WORKER_TASK, task_id),
                (WORKER_DURABLE, if durable { "1" } else { "0" }),
                (WORKER_STATE, state_id),
            ],
        )
        .await
    }

    pub async fn set_worker_worktree(
        &self,
        name: &str,
        project: &str,
        worktree: &str,
    ) -> Result<()> {
        self.set_options(
            name,
            &[(WORKER_PROJECT, project), (WORKER_WORKTREE, worktree)],
        )
        .await
    }

    pub async fn set_worker_config(&self, name: &str, session: &SessionCfg) -> Result<()> {
        // SessionCfg serialization excludes per-run worker credentials.
        let value = serde_json::to_string(session)?;
        self.set_option(name, WORKER_CONFIG, &value).await
    }

    /// Missing worker markers permit other recovery roles. Query failures must
    /// propagate: they cannot authorize fallback to a host or partial identity.
    pub async fn worker_metadata(&self, name: &str) -> Result<Option<WorkerMetadata>> {
        if self.query_option(name, WORKER).await?.as_deref() != Some("1") {
            return Ok(None);
        }
        Ok(Some(WorkerMetadata {
            session: self
                .query_option(name, WORKER_CONFIG)
                .await?
                .and_then(|value| saved_session(&value).ok().map(Box::new)),
            project: self.query_option(name, WORKER_PROJECT).await?,
            worktree: self.query_option(name, WORKER_WORKTREE).await?,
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
        session: &SessionCfg,
    ) -> Result<()> {
        let value = serde_json::to_string(session)?;
        self.set_option(name, TEMPORARY_AGENT_CONFIG, &value).await
    }

    pub(crate) async fn temporary_agent_config(&self, name: &str) -> Result<Option<SessionCfg>> {
        // Missing metadata permits resolution through worker, host, reader, or saved
        // session state. A failed query cannot authorize any adoption decision.
        self.query_option(name, TEMPORARY_AGENT_CONFIG)
            .await?
            .map(|value| saved_session(&value))
            .transpose()
    }

    /// Record the sandbox state whose image mount this session's process was launched with.
    pub(crate) async fn set_image_mount_state(&self, name: &str, state_id: &str) -> Result<()> {
        self.set_option(name, IMAGE_MOUNT_STATE, state_id).await
    }

    pub(crate) async fn image_mount_state(&self, name: &str) -> Option<String> {
        self.option(name, IMAGE_MOUNT_STATE).await
    }
}

/// A snapshot may come from the daemon before an upgrade.
fn saved_session(value: &str) -> Result<SessionCfg> {
    let mut record = serde_json::from_str(value)?;
    crate::config::AgentPermissions::upgrade_record(&mut record);
    Ok(serde_json::from_value(record)?)
}

// Activity state and its age.
impl Tmux {
    /// State ages live on the tmux server as well as in slopd's fallback file cache. The
    /// server is the durable owner for a pane that survives a daemon redeploy, just like the
    /// host marker and the pane title.
    pub async fn activity(&self, name: &str) -> Option<(State, u64)> {
        let state = match self.option(name, ACTIVITY_STATE).await?.as_str() {
            "working" => State::Working,
            "idle" => State::Idle,
            _ => return None,
        };
        let since = self.option(name, ACTIVITY_SINCE).await?.parse().ok()?;
        Some((state, since))
    }

    pub async fn set_activity(&self, name: &str, state: State, since: u64) -> Result<()> {
        let state = match state {
            State::Working => "working",
            State::Idle => "idle",
            State::Down => return self.clear_activity(name).await,
        };
        self.set_options(
            name,
            &[
                (ACTIVITY_STATE, state),
                (ACTIVITY_SINCE, &since.to_string()),
            ],
        )
        .await
    }

    /// Attempts both removals even if the first fails.
    pub async fn clear_activity(&self, name: &str) -> Result<()> {
        let state = self.unset_option(name, ACTIVITY_STATE).await;
        let since = self.unset_option(name, ACTIVITY_SINCE).await;
        match (state, since) {
            (Ok(()), Ok(())) => Ok(()),
            (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error),
            (Err(error), Err(second)) => {
                Err(error.context(format!("both activity removals failed: {second:#}")))
            }
        }
    }
}

// Option access.
// Startup input not yet submitted. The text lives in a named buffer (no command-length
// limit) and a session option names it, so both end with the tmux server. A respawned
// run reuses the session: every delivery outcome clears the record, so a later run sees
// an earlier run's text only if a daemon stopped before that outcome. Buffer names carry
// the writing daemon's instance, so startup recovery touches only a previous daemon's.
impl Tmux {
    /// Record text a new process still has to receive. Returns the buffer naming it.
    pub(crate) async fn set_startup_input(&self, name: &str, text: &str) -> Result<String> {
        let buffer = format!(
            "{}{}",
            self.own_startup_prefix(),
            uuid::Uuid::new_v4().simple()
        );
        self.load_buffer(&buffer, text.as_bytes()).await?;
        if let Err(error) = self.set_option(name, STARTUP_INPUT, &buffer).await {
            drop(self.delete_buffer(&buffer).await);
            return Err(error);
        }
        Ok(buffer)
    }

    fn own_startup_prefix(&self) -> String {
        format!("{STARTUP_BUFFER_PREFIX}{}-", self.instance)
    }

    /// Whether this daemon process wrote the record; its own delivery task still owns it.
    pub(crate) fn owns_startup_input(&self, buffer: &str) -> bool {
        buffer.starts_with(&self.own_startup_prefix())
    }

    /// The pending startup text of a pane, with the buffer that holds it.
    pub(crate) async fn startup_input(&self, name: &str) -> Result<Option<(String, String)>> {
        let Some(buffer) = self.query_option(name, STARTUP_INPUT).await? else {
            return Ok(None);
        };
        if !buffer.starts_with(STARTUP_BUFFER_PREFIX) {
            return Ok(None);
        }
        // A buffer deleted after the option was read means the input was settled.
        match self.run(&["show-buffer", "-b", &buffer]).await {
            Ok(text) => Ok(Some((buffer, text))),
            Err(_) => Ok(None),
        }
    }

    /// Forget one recorded input. The pane may be gone; the buffer is removed regardless,
    /// and the option only while it still names this buffer.
    pub(crate) async fn clear_startup_input(&self, name: &str, buffer: &str) {
        if self.option(name, STARTUP_INPUT).await.as_deref() == Some(buffer) {
            drop(self.unset_option(name, STARTUP_INPUT).await);
        }
        drop(self.delete_buffer(buffer).await);
    }

    /// A previous daemon's startup buffers no pane names: their pane ended while no daemon
    /// was running. This daemon's own buffers belong to its delivery tasks and are kept.
    pub(crate) async fn prune_startup_buffers(
        &self,
        keep: &std::collections::HashSet<String>,
    ) -> Result<()> {
        let names = self.run(&["list-buffers", "-F", "#{buffer_name}"]).await?;
        for buffer in names.lines().map(str::trim) {
            if buffer.starts_with(STARTUP_BUFFER_PREFIX)
                && !self.owns_startup_input(buffer)
                && !keep.contains(buffer)
            {
                drop(self.delete_buffer(buffer).await);
            }
        }
        Ok(())
    }

    async fn load_buffer(&self, buffer: &str, bytes: &[u8]) -> Result<()> {
        use tokio::io::AsyncWriteExt;
        let mut child = tokio::process::Command::new("tmux")
            .args(self.socket_args())
            .args(["load-buffer", "-b", buffer, "-"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()?;
        // tmux reads until EOF: close stdin before waiting.
        {
            let mut stdin = child.stdin.take().context("load-buffer stdin")?;
            stdin.write_all(bytes).await?;
            stdin.shutdown().await?;
        }
        let out = child.wait_with_output().await?;
        anyhow::ensure!(
            out.status.success(),
            "tmux load-buffer failed: {}",
            crate::sandbox::sanitize_diagnostic(&String::from_utf8_lossy(&out.stderr))
        );
        Ok(())
    }

    async fn delete_buffer(&self, buffer: &str) -> Result<()> {
        self.run(&["delete-buffer", "-b", buffer]).await?;
        Ok(())
    }
}

impl Tmux {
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

    pub(super) async fn set_option(&self, name: &str, option: &str, value: &str) -> Result<()> {
        self.set_options(name, &[(option, value)]).await
    }

    /// Set options in order in one tmux process; a failure skips the ones after it.
    async fn set_options(&self, name: &str, options: &[(&str, &str)]) -> Result<()> {
        let target = window_target(name);
        let values: Vec<String> = options
            .iter()
            .map(|(_, value)| literal(value).into_owned())
            .collect();
        let mut args = Vec::new();
        for ((option, _), value) in options.iter().zip(&values) {
            if !args.is_empty() {
                args.push(";");
            }
            args.extend(["set-option", "-t", &target, option, value]);
        }
        self.run(&args).await?;
        Ok(())
    }

    async fn unset_option(&self, name: &str, option: &str) -> Result<()> {
        self.run(&["set-option", "-uq", "-t", &window_target(name), option])
            .await?;
        Ok(())
    }

    /// A stored option without surrounding blanks; `None` when unset or blank.
    pub(super) async fn query_option(&self, name: &str, option: &str) -> Result<Option<String>> {
        let value = self
            .run(&["show-options", "-qv", "-t", &window_target(name), option])
            .await?;
        let value = value.trim();
        Ok((!value.is_empty()).then(|| value.to_owned()))
    }

    pub(super) async fn option(&self, name: &str, option: &str) -> Option<String> {
        self.query_option(name, option).await.ok().flatten()
    }
}

#[cfg(test)]
#[path = "metadata_tests.rs"]
mod tests;
