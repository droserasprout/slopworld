//! tmux server startup, readiness, and server-wide terminal options.

use super::*;

impl Tmux {
    /// `list-sessions` returns a nonzero exit code if the server is stopped or has no sessions.
    /// Only a stopped server produces the corresponding stderr message.
    /// A missing binary means no server unless the socket accepts connections; that
    /// server may still serve panes, so it is an error and destructive callers refuse.
    pub(super) async fn server_running(&self) -> Result<bool> {
        let output = match Command::new("tmux")
            .args(self.socket_args())
            .arg("list-sessions")
            .output()
            .await
        {
            Ok(output) => output,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if self.socket_accepts() {
                    return Err(error).context(
                        "checking tmux server: tmux cannot be run, but its server socket accepts connections",
                    );
                }
                return Ok(false);
            }
            Err(error) => return Err(error).context("checking tmux server"),
        };
        if output.status.success() {
            return Ok(true);
        }
        let error = String::from_utf8_lossy(&output.stderr);
        if error.trim() == "no sessions" {
            return Ok(true);
        }
        if error.starts_with("no server running on ")
            || (error.starts_with("error connecting to ")
                && (error.contains("(No such file or directory)")
                    || error.contains("(Connection refused)")))
        {
            return Ok(false);
        }
        bail!("cannot check tmux server: {}", error.trim());
    }

    fn socket_file(&self) -> std::path::PathBuf {
        let socket = std::path::Path::new(&self.socket);
        if socket.is_absolute() {
            return socket.to_path_buf();
        }
        crate::sandbox::host_tmux_dir().join(socket)
    }

    /// Whether a server may be listening. A missing file or refused connection (stale
    /// socket) means no; any other probe error may still be one.
    fn socket_accepts(&self) -> bool {
        match std::os::unix::net::UnixStream::connect(self.socket_file()) {
            Ok(_) => true,
            Err(error) => !matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ),
        }
    }

    /// tmux inherits the caller's cgroup unless it starts in a separate systemd user unit.
    /// `tmux start-server` forks, so a scope can terminate before the server.
    /// Use a `Type=forking` unit. Verify the socket before proceeding.
    /// If systemd is unavailable, start the server directly.
    pub async fn ensure_server(&self) -> Result<()> {
        if self.server_running().await? {
            self.configure_emoji_widths().await;
            self.configure_terminal_colors().await;
            self.configure_application_titles().await?;
            return Ok(());
        }

        // Independent sockets must not compete for a fixed unit, and a recently
        // stopped server's unit may still be waiting for systemd to collect it.
        let unit_name = format!("slopworld-tmux-{}", uuid::Uuid::new_v4());
        let unit = self.start_server_unit(&unit_name).await;

        // systemd-run returns when it queues the job. Check the socket to confirm server startup.
        let mut up = false;
        if matches!(&unit, Ok(s) if s.success()) {
            for _ in 0..20 {
                if self.server_running().await? {
                    up = true;
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        }

        if up {
            tracing::info!(unit = %unit_name, "tmux server started in a transient user service");
        } else {
            match unit {
                Ok(s) if s.success() => {
                    tracing::warn!(unit = %unit_name, "The tmux unit started no server. slopd will start tmux inline.")
                }
                Ok(s) => tracing::warn!("systemd-run failed ({s}). slopd will start tmux inline."),
                Err(_) => {
                    tracing::warn!("systemd-run is unavailable. slopd will start tmux inline.")
                }
            }
            self.run(&["start-server", ";", "set-option", "-s", "exit-empty", "off"])
                .await
                .context("starting tmux inline")?;
            if !self.server_running().await? {
                bail!("tmux inline startup left no ready server");
            }
        }

        // Panes inherit this at creation, so it has to be in place before the first
        // session is spawned.
        let limit = crate::tmux::SCROLLBACK_LINES.to_string();
        drop(
            self.run(&["set-option", "-g", "history-limit", &limit])
                .await,
        );
        self.configure_emoji_widths().await;
        self.configure_terminal_colors().await;
        self.configure_application_titles().await?;
        Ok(())
    }

    async fn start_server_unit(&self, name: &str) -> std::io::Result<std::process::ExitStatus> {
        let mut command = Command::new("systemd-run");
        command
            .args(["--user", "--quiet", "--collect"])
            .arg(format!("--unit={name}"))
            .arg("--property=Type=forking")
            // One OOM-killed pane process must not stop the unit, and with it every pane
            // that stayed in this cgroup and the server itself.
            .arg("--property=OOMPolicy=continue");
        // Test fixtures kill their server on drop, but a killed test run never drops them:
        // the unit must not outlive any test run.
        #[cfg(test)]
        command.arg(format!("--property=RuntimeMaxSec={TEST_SERVER_MAX_SECS}"));
        // Services inherit the manager's environment, not the client's. The
        // server and every client must resolve -L against the same socket root.
        if std::env::var_os("TMUX_TMPDIR").is_some() {
            command.arg("--setenv=TMUX_TMPDIR");
        }
        command
            .args(["--", "tmux"])
            .args(self.socket_args())
            .args(["start-server", ";", "set-option", "-s", "exit-empty", "off"])
            .status()
            .await
    }

    /// Answer programs that query the terminal's colors with `colors`, and tell those that
    /// asked to hear of theme changes. A server started later takes them too.
    pub(crate) async fn set_terminal_colors(&self, colors: TerminalColors) {
        {
            let mut current = self.terminal_colors.lock().await;
            if *current == Some(colors) {
                return;
            }
            *current = Some(colors);
        }
        if matches!(self.server_running().await, Ok(true)) {
            self.configure_terminal_colors().await;
        }
    }

    /// Control clients have no colors of their own, so tmux would report black; it answers
    /// from the window style instead.
    async fn configure_terminal_colors(&self) {
        // Held through the command, so an older report never lands after a newer one.
        let current = self.terminal_colors.lock().await;
        let Some(colors) = *current else {
            return;
        };
        let hex = |[r, g, b]: [u8; 3]| format!("#{r:02x}{g:02x}{b:02x}");
        let style = format!(
            "fg={},bg={}",
            hex(colors.foreground),
            hex(colors.background)
        );
        if let Err(error) = self
            .run(&["set-option", "-wg", "window-style", &style])
            .await
        {
            tracing::warn!("cannot set tmux terminal colors: {error:#}");
        }
    }

    async fn configure_emoji_widths(&self) {
        if let Err(error) = self
            .run(&[
                "set-option",
                "-s",
                "codepoint-widths[0]",
                EMOJI_MODIFIER_WIDTHS,
            ])
            .await
        {
            tracing::warn!("cannot set tmux emoji modifier widths: {error:#}");
        }
    }
}

/// How long a tmux server started by a test may run.
#[cfg(test)]
const TEST_SERVER_MAX_SECS: u32 = 600;

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;
