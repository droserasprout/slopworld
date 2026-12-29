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

mod command;
mod redaction;
pub(crate) use redaction::sanitize_process_argv;
use redaction::{redact_known, sanitize_command, sanitize_environment, sanitize_section};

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
    /// The guest directory passed to Bubblewrap before it searches for the command.
    pub(crate) cwd: String,
    pub(crate) environment: Vec<String>,
    pub(crate) mounts: Vec<String>,
    pub(crate) command: Vec<String>,
    pub(crate) known_secrets: Vec<String>,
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

pub(crate) const SECRET_ARGS_FD: &str = "3";

/// Opens the secrets file on the descriptor, deletes it, then runs bwrap. pasta
/// closes inherited descriptors, so this runs after it and immediately before bwrap.
const SECRET_LAUNCHER: &str = r#"exec 3<"$1" || exit 126; rm -f -- "$1"; shift; exec "$@""#;

/// Launch secrets stay out of argv (`pane_start_command`, world-readable `/proc/PID/cmdline`);
/// bwrap reads them from [`SECRET_ARGS_FD`] at `--args`, keeping their precedence.
#[derive(Clone)]
pub(crate) struct LaunchSecrets {
    /// Read after tmux starts the launcher. Like the descriptor this never
    /// appears in pane metadata, logs or the saved launch plan.
    pub(crate) prompt: Option<String>,
    /// Host-only file in the session's private state directory; the guest never mounts it.
    pub(crate) path: std::path::PathBuf,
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

// The prompt always ends in the fixed worker instructions, so command
// substitution cannot trim trailing newlines belonging to the task.
const PROMPT_LAUNCHER: &str = r#"exec 3<"$1" 4<"$1.prompt" || exit 126; rm -f -- "$1" "$1.prompt"; shift; prompt=$(cat <&4) || exit 126; exec 4<&-; exec "$@" "$prompt""#;
const FILE_LAUNCHER: &str =
    r#"exec 3<"$1" 4<"$1.prompt" || exit 126; rm -f -- "$1" "$1.prompt"; shift; exec "$@""#;
const GUEST_PROMPT: &str = "/tmp/.slopworld-worker-prompt";
const ARG_LIMIT: usize = 128 * 1024;

impl LaunchSecrets {
    fn launcher(&self) -> Vec<String> {
        vec![
            "/bin/sh".into(),
            "-c".into(),
            match &self.prompt {
                Some(text) if text.len() >= ARG_LIMIT => FILE_LAUNCHER,
                Some(_) => PROMPT_LAUNCHER,
                None => SECRET_LAUNCHER,
            }
            .into(),
            "slopd-launch".into(),
            self.path.to_string_lossy().into_owned(),
        ]
    }

    /// Write the descriptor file just before tmux runs the launcher, which deletes it.
    /// Not synced: the file is read once, at once.
    pub(crate) async fn write(&self) -> Result<()> {
        anyhow::ensure!(
            self.args.iter().all(|arg| !arg.contains('\0')),
            "launch secret contains a NUL byte"
        );
        let mut text = String::new();
        for arg in &self.args {
            text.push_str(arg);
            text.push('\0');
        }
        if let Some(prompt) = &self.prompt {
            crate::paths::write_unsynced(self.path.with_extension("prompt"), prompt.clone())
                .await?;
        }
        crate::paths::write_unsynced(self.path.clone(), text)
            .await
            .with_context(|| format!("writing {}", self.path.display()))
    }

    pub(crate) fn discard(&self) {
        discard_file(&self.path);
        discard_file(&self.path.with_extension("prompt"));
    }
}

pub(crate) fn launch_args_path(session: &SessionCfg) -> Result<std::path::PathBuf> {
    Ok(super::state_dir(session)?.join("launch-args"))
}

/// Remove a descriptor file the launcher never consumed (pasta, systemd-run or the pane
/// died first), so a live credential does not stay at rest.
pub(crate) fn discard_launch_args(session: &SessionCfg) {
    if let Ok(path) = launch_args_path(session) {
        discard_file(&path);
        discard_file(&path.with_extension("prompt"));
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
    /// Add exactly one positional argument after all configured flags. Over the
    /// Linux single-argument limit the full text stays in a private guest file.
    pub(crate) fn worker_prompt(&mut self, mut text: String) -> Result<()> {
        anyhow::ensure!(!text.contains('\0'), "Worker prompt contains a NUL byte");
        let secrets = self
            .secrets
            .as_mut()
            .context("Worker launch requires a private descriptor")?;
        if text.trim_start().starts_with(['-', '/', '!']) {
            text.insert_str(0, "Your task follows.\n");
        }
        if text.len() >= ARG_LIMIT {
            self.mounts
                .extend(["--perms", "0600", "--ro-bind-data", "4", GUEST_PROMPT].map(String::from));
            self.command.push(format!(
                "Read {GUEST_PROMPT} in full and carry out the task and instructions there."
            ));
        }
        secrets.prompt = Some(text);
        Ok(())
    }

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

    /// One log line of the redacted argv, shell-quoted; never built from raw arguments.
    /// Journald stores each output line as its own entry, so a plan must not span lines.
    pub(crate) fn render_line(&self) -> String {
        self.view()
            .argv
            .iter()
            .map(|arg| shell_quote(arg).replace('\n', "\\n"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Save the redacted view beside the session's private state.
    /// Configured private mounts do not expose this file to the guest.
    pub(crate) async fn save(&self, session: &SessionCfg) -> Result<()> {
        let dir = super::state_dir(session)?;
        self.save_at(&dir.join("launch-plan.json")).await?;
        // Every launch replaces the pins too: an earlier launch's would report lapses
        // against binds this sandbox never made.
        let args: Vec<String> = self.bwrap.iter().chain(&self.mounts).cloned().collect();
        let pins = tokio::task::spawn_blocking(move || super::pins::from_args(&args)).await?;
        super::pins::save(session, pins).await
    }

    /// Not synced: every launch writes it again.
    async fn save_at(&self, path: &Path) -> Result<()> {
        let text = serde_json::to_string_pretty(&self.view())? + "\n";
        crate::paths::write_unsynced(path.to_owned(), text).await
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
    // The file was redacted when it was saved, and the guest never mounts it. Apply the
    // save-time structural rules again so environment values and command arguments stay
    // hidden even in an edited file; paths and wrapper options are shown as saved.
    let environment = sanitize_environment(&view.environment, &[]);
    let command = sanitize_command(&view.command, &[]);
    let argv = lower_view(
        &view.limits,
        &view.pasta,
        &view.launcher,
        &view.bwrap,
        &view.mounts,
        &environment,
        &command,
    );
    PlanView {
        version: 1,
        session: REDACTED.into(),
        limits: view.limits.clone(),
        pasta: view.pasta.clone(),
        bwrap: view.bwrap.clone(),
        environment,
        mounts: view.mounts.clone(),
        command,
        argv,
        launcher: view.launcher.clone(),
        descriptor: sanitize_environment(&view.descriptor, &[]),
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
