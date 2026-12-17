//! Check before launch that bwrap can find the agent's executable.
//!
//! Without this check a missing CLI starts a pane that bwrap ends at once with
//! `execvp NAME: No such file or directory`, and the start request reports success.
//! The plan owns the launch PATH; session start (`session/lifecycle/start.rs`) refuses
//! the launch with this message, so it reaches the client and slopctl as the start error.

use std::path::{Component, Path};

use anyhow::{Result, bail};

use super::super::mount_args::{MountArg, mount_args};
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
    /// This checks absolute paths on the host. Relative PATH entries use the mount
    /// backing the candidate in the launch directory, when it can be determined.
    pub(crate) fn check_command(&self) -> Result<()> {
        let Some(executable) = self.command.first() else {
            bail!("agent command has no executable");
        };
        if executable.starts_with('/') {
            if crate::runtime::is_executable(Path::new(executable)) {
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
        let mounts: Vec<_> = mount_args(self.bwrap.iter().chain(&self.mounts)).collect();
        for directory in std::env::split_paths(search_path) {
            if directory.is_absolute() {
                if crate::runtime::is_executable(&directory.join(executable)) {
                    return Ok(());
                }
            } else if relative_candidate(&mounts, Path::new(&self.cwd), &directory.join(executable))
                != Some(false)
            {
                // An executable match or an unknown guest path must be left to execvp.
                return Ok(());
            }
        }
        bail!(
            "The agent command {executable} was not found on the launch PATH: {search_path}. \
             Install it in one of these directories, or add its directory to PATH. \
             See {MISSING_COMMAND_GUIDE}"
        )
    }
}

/// Whether a relative candidate is executable at its known host path. Traversal
/// through a guest parent or symlink can land in another mount, so an inconclusive
/// host check leaves the lookup to execvp.
fn relative_candidate(mounts: &[MountArg<'_>], cwd: &Path, relative: &Path) -> Option<bool> {
    if relative
        .components()
        .any(|part| part == Component::ParentDir)
    {
        return None;
    }
    let candidate = cwd.join(relative);
    let mount = mounts
        .iter()
        .rev()
        .find(|mount| candidate.starts_with(mount.guest()))?;
    let MountArg::Bind { source, guest } = mount else {
        return None;
    };
    let suffix = candidate.strip_prefix(guest).ok()?;
    if suffix.as_os_str().is_empty() {
        return Some(crate::runtime::is_executable(source));
    }
    if crate::runtime::is_executable(&source.join(suffix)) {
        return Some(true);
    }
    for part in suffix
        .ancestors()
        .filter(|part| !part.as_os_str().is_empty())
    {
        if std::fs::symlink_metadata(source.join(part)).is_ok_and(|meta| meta.is_symlink()) {
            return None;
        }
    }
    Some(false)
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
