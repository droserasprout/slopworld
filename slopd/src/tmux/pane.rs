//! Pane lifecycle: create a session, start its command once a reader is attached, keep
//! its exit for the reader, and read how it ended.

use anyhow::{Result, bail};

use super::{Tmux, literal, metadata, pane_target, start_directory, window_target};

/// Last argument of [`PLACEHOLDER_ARGV`]: `$0` of its shell, which marks the pane.
const PLACEHOLDER_MARK: &str = "slopworld-start-placeholder";

/// The silent process a new pane runs until its reader attaches and `start_command`
/// replaces it. tmux reports it as the pane's start command until then, so a pane that
/// still shows the mark belongs to a start that never finished.
pub(crate) const PLACEHOLDER_ARGV: [&str; 4] =
    ["sh", "-c", "exec sleep 2147483647", PLACEHOLDER_MARK];

impl Tmux {
    /// Sessions whose pane was never given its real command: a daemon that died, or was
    /// stopped, mid-start left them, and they run nothing but the placeholder.
    pub(crate) async fn placeholder_sessions(&self) -> Result<Vec<String>> {
        Ok(self
            .list_sessions("#{session_name}\t#{pane_start_command}")
            .await?
            .into_iter()
            .filter_map(|line| {
                let (name, command) = line.split_once('\t')?;
                // tmux quotes arguments that contain spaces; the mark has none.
                (command.split(' ').next_back() == Some(PLACEHOLDER_MARK)).then(|| name.to_owned())
            })
            .collect())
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
        let dir = start_directory(dir);
        let argv: Vec<_> = argv.iter().map(|arg| literal(arg)).collect();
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
            &dir,
        ];
        args.push("--");
        args.extend(argv.iter().map(AsRef::as_ref));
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
                metadata::HOST,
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
        self.faults.take_start_command()?;
        let target = pane_target(name);
        let dir = start_directory(dir);
        let argv: Vec<_> = argv.iter().map(|arg| literal(arg)).collect();
        let mut args = vec!["respawn-pane", "-k", "-t", &target, "-c", &dir, "--"];
        args.extend(argv.iter().map(AsRef::as_ref));
        self.run(&args).await?;
        Ok(())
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
}

pub(super) fn agent_input_active(value: &str) -> bool {
    value.trim().split_once('|').is_some_and(|(dead, command)| {
        dead == "0" && !command.is_empty() && !crate::sandbox::is_shell_command(command)
    })
}
