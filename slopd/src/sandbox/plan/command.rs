//! Check before launch that bwrap can find the agent's executable.
//!
//! Without this check a missing CLI starts a pane that bwrap ends at once with
//! `execvp NAME: No such file or directory`, and the start request reports success.
//! The plan owns the launch PATH; session start (`session/lifecycle/start.rs`) refuses
//! the launch with this message, so it reaches the client and slopctl as the start error.

use anyhow::{Result, bail};

use super::LaunchPlan;

/// Where the troubleshooting page explains a missing agent CLI.
pub(crate) const MISSING_COMMAND_GUIDE: &str =
    "https://slopworld.space/docs/resources/troubleshooting.html#the-agent-command-is-not-found";

/// glibc's execvp search path when PATH is unset.
const DEFAULT_SEARCH_PATH: &str = "/bin:/usr/bin";

impl LaunchPlan {
    /// The PATH the command receives. The descriptor's values follow the plain
    /// environment in bwrap's argument order, so its last PATH wins.
    pub(crate) fn search_path(&self) -> &str {
        let descriptor = self.secrets.as_ref().map(|secrets| secrets.args.as_slice());
        [Some(self.environment.as_slice()), descriptor]
            .into_iter()
            .flatten()
            .flat_map(|args| args.windows(3))
            .rev()
            .find_map(|window| match window {
                [flag, name, value] if flag == "--setenv" && name == "PATH" => Some(value.as_str()),
                _ => None,
            })
            .unwrap_or(DEFAULT_SEARCH_PATH)
    }

    /// Refuse a command bwrap cannot find, naming it and the PATH searched.
    ///
    /// This looks at host paths. The sandbox binds host directories at the same paths,
    /// so a command absent on the host is absent inside too; private copies replace
    /// configuration, not PATH directories. A command present on the host but hidden by
    /// the sandbox still fails in the pane, where bwrap says so.
    pub(crate) fn check_command(&self) -> Result<()> {
        let Some(executable) = self.command.first() else {
            bail!("agent command has no executable");
        };
        if executable.starts_with('/') {
            if crate::runtime::executable(executable.into()) {
                return Ok(());
            }
            bail!(
                "The agent command {executable} does not exist or is not executable on the \
                 daemon's machine. See {MISSING_COMMAND_GUIDE}"
            );
        }
        // A relative path names a file in the launch directory; bwrap reports it if missing.
        if executable.contains('/') {
            return Ok(());
        }
        let search_path = self.search_path();
        if crate::runtime::find_executable_in(executable, search_path.as_ref()).is_some() {
            return Ok(());
        }
        bail!(
            "The agent command {executable} was not found on the daemon's PATH: {search_path}. \
             Install it in one of these directories, or add its directory to the daemon's \
             PATH. See {MISSING_COMMAND_GUIDE}"
        )
    }
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
