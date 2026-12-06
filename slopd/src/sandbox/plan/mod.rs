//! Build sandbox launch plans and redacted operator views.
//!
//! Keep raw arguments in the plan until the daemon starts the session.
//! Logs, API responses, and saved files use the redacted view.
//! The view removes known secrets and sensitive values.
//! After a restart, structural rules still hide agent tokens that the daemon no longer knows.

use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::config::SessionCfg;

mod redaction;
pub(crate) use redaction::sanitize_process_argv;
use redaction::{
    redact_known, sanitize_command, sanitize_environment, sanitize_process_arg, sanitize_section,
};

pub(crate) const REDACTED: &str = "<redacted>";
pub(crate) const UNKNOWN_ARG: &str = "<arg>";

/// Keep the six diagnostic sections separate from the argument list.
/// Combine them immediately before sending them to tmux. Never display raw arguments.
#[derive(Debug, Clone)]
pub(crate) struct LaunchPlan {
    /// Values bwrap reads from a descriptor rather than from its argv.
    pub(crate) secrets: Option<LaunchSecrets>,
    pub(crate) session: String,
    pub(crate) limits: Vec<String>,
    pub(crate) pasta: Vec<String>,
    pub(crate) bwrap: Vec<String>,
    pub(crate) environment: Vec<String>,
    pub(crate) mounts: Vec<String>,
    pub(crate) command: Vec<String>,
    pub(crate) known_secrets: Vec<String>,
    /// Host directories resolved with the mounts; launch must not reread the catalog.
    pub(crate) cache_dirs: Vec<String>,
}

/// Define the fields for saved plans and API responses.
/// The strings are sanitized before storage. A saved file cannot reveal an agent token after restart.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct PlanView {
    pub(crate) version: u8,
    pub(crate) session: String,
    pub(crate) limits: Vec<String>,
    pub(crate) pasta: Vec<String>,
    pub(crate) bwrap: Vec<String>,
    pub(crate) environment: Vec<String>,
    pub(crate) mounts: Vec<String>,
    pub(crate) command: Vec<String>,
    pub(crate) argv: Vec<String>,
    /// Descriptor launcher between pasta and bwrap; empty without launch secrets.
    #[serde(default)]
    pub(crate) launcher: Vec<String>,
    /// The descriptor's bwrap options with values redacted: names and precedence only.
    #[serde(default)]
    pub(crate) descriptor: Vec<String>,
}

/// The descriptor bwrap's `--args` reads launch secrets from.
pub(crate) const SECRET_ARGS_FD: &str = "3";

/// Opens the secrets file on the descriptor, deletes it, then runs bwrap. pasta
/// closes inherited descriptors, so this runs after it and immediately before bwrap.
const SECRET_LAUNCHER: &str = r#"exec 3<"$1" || exit 126; rm -f -- "$1"; shift; exec "$@""#;

/// Launch secrets never enter argv: tmux reports a pane's argv as
/// `pane_start_command`, and `/proc/PID/cmdline` is readable by every local user.
/// bwrap reads these options from [`SECRET_ARGS_FD`] at the `--args` position
/// in the environment section, so their precedence over preset values is unchanged.
#[derive(Clone)]
pub(crate) struct LaunchSecrets {
    /// Host-only file in the session's private state directory; the guest never mounts it.
    pub(crate) path: std::path::PathBuf,
    /// bwrap options such as `--setenv SLOPD_TOKEN VALUE`.
    pub(crate) args: Vec<String>,
}

impl std::fmt::Debug for LaunchSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaunchSecrets")
            .field("path", &self.path)
            .field("args", &REDACTED)
            .finish()
    }
}

impl LaunchSecrets {
    fn launcher(&self) -> Vec<String> {
        vec![
            "/bin/sh".into(),
            "-c".into(),
            SECRET_LAUNCHER.into(),
            "slopd-launch".into(),
            self.path.to_string_lossy().into_owned(),
        ]
    }

    /// Write the descriptor file just before tmux runs the launcher, which deletes it.
    pub(crate) fn write(&self) -> Result<()> {
        anyhow::ensure!(
            self.args.iter().all(|arg| !arg.contains('\0')),
            "launch secret contains a NUL byte"
        );
        let mut text = String::new();
        for arg in &self.args {
            text.push_str(arg);
            text.push('\0');
        }
        crate::paths::write_atomic(&self.path, &text, Some(0o600))
            .with_context(|| format!("writing {}", self.path.display()))
    }

    /// Remove a file the launcher never consumed, such as after a rejected launch.
    pub(crate) fn discard(&self) {
        discard_file(&self.path);
    }
}

/// The session's descriptor file, in its host-only private state directory.
pub(crate) fn launch_args_path(session: &SessionCfg) -> Result<std::path::PathBuf> {
    Ok(super::state_dir(session)?.join("launch-args"))
}

/// Remove a descriptor file the launcher never consumed: pasta, systemd-run or the
/// pane can die before the launcher opens it. Exit and stop cleanup call this, so a
/// live credential does not stay at rest until the next start overwrites it.
pub(crate) fn discard_launch_args(session: &SessionCfg) {
    if let Ok(path) = launch_args_path(session) {
        discard_file(&path);
    }
}

fn discard_file(path: &Path) {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => tracing::warn!("removing {}: {error}", path.display()),
    }
}

impl LaunchPlan {
    fn launcher(&self) -> Vec<String> {
        self.secrets
            .as_ref()
            .map(LaunchSecrets::launcher)
            .unwrap_or_default()
    }

    /// Convert the plan sections to the argument list for `tmux new-session`.
    pub(crate) fn lower(&self) -> Vec<String> {
        lower_view(
            &self.limits,
            &self.pasta,
            &self.launcher(),
            &self.bwrap,
            &self.mounts,
            &self.environment,
            &self.command,
        )
    }

    /// The argv bwrap effectively parses: `--args FD` replaced by the descriptor's options.
    #[cfg(test)]
    pub(crate) fn lower_resolved(&self) -> Vec<String> {
        let mut argv = self.lower();
        if let Some(secrets) = &self.secrets
            && let Some(at) = argv
                .windows(2)
                .position(|w| w[0] == "--args" && w[1] == SECRET_ARGS_FD)
        {
            argv.splice(at..at + 2, secrets.args.iter().cloned());
        }
        argv
    }

    pub(crate) fn view(&self) -> PlanView {
        let limits = sanitize_section(&self.limits, &self.known_secrets);
        let pasta = sanitize_section(&self.pasta, &self.known_secrets);
        let launcher = sanitize_section(&self.launcher(), &self.known_secrets);
        let bwrap = sanitize_section(&self.bwrap, &self.known_secrets);
        let environment = sanitize_environment(&self.environment, &self.known_secrets);
        let descriptor = self
            .secrets
            .as_ref()
            .map(|secrets| sanitize_environment(&secrets.args, &self.known_secrets))
            .unwrap_or_default();
        let mounts = sanitize_section(&self.mounts, &self.known_secrets);
        let command = sanitize_command(&self.command, &self.known_secrets);
        let argv = lower_view(
            &limits,
            &pasta,
            &launcher,
            &bwrap,
            &mounts,
            &environment,
            &command,
        );
        PlanView {
            version: 1,
            session: redact_known(&self.session, &self.known_secrets),
            limits,
            pasta,
            bwrap,
            environment,
            mounts,
            command,
            argv,
            launcher,
            descriptor,
        }
    }

    /// Format operator output from the redacted view, never from raw arguments.
    pub(crate) fn render_human(&self) -> String {
        render_view_human(&self.view())
    }

    /// Save the redacted view beside the session's private state.
    /// Configured private mounts do not expose this file to the guest.
    pub(crate) fn save(&self, session: &SessionCfg) -> Result<()> {
        let dir = super::state_dir(session)?;
        std::fs::create_dir_all(&dir).with_context(|| format!("making {}", dir.display()))?;
        self.save_at(&dir.join("launch-plan.json"))
    }

    fn save_at(&self, path: &Path) -> Result<()> {
        let text = serde_json::to_string_pretty(&self.view())? + "\n";
        crate::paths::write_atomic(path, &text, Some(0o600))
    }
}

/// Internal comparison input is never serialized into diagnostics.
pub(super) struct InspectionPlan {
    pub(super) view: PlanView,
    pub(super) executable: Option<String>,
}

pub(super) fn read_for_inspection(session: &SessionCfg) -> Result<Option<InspectionPlan>> {
    let path = super::state_dir(session)?.join("launch-plan.json");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
    };
    let view: PlanView = serde_json::from_str(&text)
        .with_context(|| format!("parsing saved launch plan {}", path.display()))?;
    // Treat saved files as untrusted input, including files with manual changes.
    // Only fixed diagnostics and canonical scope identity survive in the view.
    // Keep the executable solely for internal equality checks, never serialization.
    let executable = view
        .command
        .first()
        .filter(|command| {
            !command.is_empty() && !command.contains(REDACTED) && command.as_str() != UNKNOWN_ARG
        })
        .cloned();
    let mut view = sanitize_view(&view);
    view.session.clone_from(&session.name);
    Ok(Some(InspectionPlan { view, executable }))
}

pub(crate) fn render_view_human(view: &PlanView) -> String {
    let mut out = format!("session: {}\n", view.session);
    for (name, args) in [
        ("limits", &view.limits),
        ("pasta", &view.pasta),
        ("launcher", &view.launcher),
        ("bwrap", &view.bwrap),
        ("environment", &view.environment),
        ("descriptor", &view.descriptor),
        ("mounts", &view.mounts),
        ("command", &view.command),
    ] {
        out.push_str(name);
        out.push_str(":\n");
        if args.is_empty() {
            out.push_str("  (none)\n");
        } else {
            for arg in args {
                out.push_str("  ");
                out.push_str(&shell_quote(arg));
                out.push('\n');
            }
        }
    }
    out
}

pub(crate) fn shell_quote(value: &str) -> String {
    if !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_./:@%+=,-".contains(&byte))
    {
        return value.to_string();
    }
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// Remove subprocess details that can include command-line credentials.
/// The caller can still report that tmux rejected the operation.
pub(crate) fn sanitize_diagnostic(_text: &str) -> String {
    // Some tmux versions include the full `new-session -- argv` command in errors.
    // The error format does not separate arguments from other details.
    // Keep only a fixed message about the failed operation.
    "details omitted by launch redaction policy".into()
}

fn lower_view(
    limits: &[String],
    pasta: &[String],
    launcher: &[String],
    bwrap: &[String],
    mounts: &[String],
    environment: &[String],
    command: &[String],
) -> Vec<String> {
    let mut argv = Vec::new();
    argv.extend(limits.iter().cloned());
    argv.extend(pasta.iter().cloned());
    argv.extend(launcher.iter().cloned());
    argv.extend(bwrap.iter().cloned());
    argv.extend(mounts.iter().cloned());
    argv.extend(environment.iter().cloned());
    argv.push("--".into());
    argv.extend(command.iter().cloned());
    argv
}

fn sanitize_view(view: &PlanView) -> PlanView {
    // Only fixed diagnostics and a validated launch-scope identity survive an
    // untrusted saved file. Paths, keys, executable names and wrapper values may
    // contain credentials that are no longer known after a daemon restart.
    let limits = view
        .limits
        .iter()
        .map(|arg| {
            if launch_scope(arg).is_some() {
                arg.clone()
            } else {
                sanitize_process_arg(arg)
            }
        })
        .collect::<Vec<_>>();
    let pasta = sanitize_process_argv(&view.pasta);
    let launcher = sanitize_process_argv(&view.launcher);
    let bwrap = sanitize_process_argv(&view.bwrap);
    let environment = sanitize_process_argv(&view.environment);
    let mounts = sanitize_process_argv(&view.mounts);
    let command = sanitize_process_argv(&view.command);
    let argv = lower_view(
        &limits,
        &pasta,
        &launcher,
        &bwrap,
        &mounts,
        &environment,
        &command,
    );
    PlanView {
        version: 1,
        session: REDACTED.into(),
        limits,
        pasta,
        bwrap,
        environment,
        mounts,
        command,
        argv,
        launcher,
        descriptor: sanitize_process_argv(&view.descriptor),
    }
}

/// A fixed prefix and canonical UUID keep scope identity safe for persisted views.
pub(super) fn launch_scope(arg: &str) -> Option<&str> {
    let unit = arg.strip_prefix("--unit=")?;
    let id = unit.strip_prefix("slopworld-")?.strip_suffix(".scope")?;
    let parsed = uuid::Uuid::parse_str(id).ok()?;
    (parsed.to_string() == id).then_some(unit)
}

#[cfg(test)]
mod tests;
