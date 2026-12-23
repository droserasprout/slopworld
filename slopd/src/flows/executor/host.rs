//! `host.run` and `prompt`.
//!
//! `host.run` executes an allowlisted program outside the sandbox: the command must equal
//! an entry of `ctx.host_commands` (the owner's grant narrowed by the flow's limits), is
//! resolved on the daemon's PATH before the script's environment applies, and runs without
//! a shell (values reach it only as arguments and environment variables; `PATH`, loader,
//! shell and interpreter startup variables are refused), in a worktree of the run's project or the project
//! checkout, in its own process group with a timeout (default 10m) and each output stream
//! capped at [`OUTPUT_CAP`]. A non-zero exit or a timeout is a value.
//!
//! `prompt` renders a Library prompt (kind `prompt`) with `{{name}}` placeholders, the
//! syntax Library prompts already use (`prompt::render_vars`).
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use serde::Deserialize;
use serde_json::Value as Json;

use super::args::decode;
use super::worktrees::record;
use super::{done, project, require};
use crate::application::Application;
use crate::config::LibraryItemKind;
use crate::flows::api::call::Call;
use crate::flows::api::values;
use crate::flows::exec::{Executed, RunContext};
use crate::process::{CaptureLimits, TimedOut};

/// Bytes kept of each of stdout and stderr.
pub(super) const OUTPUT_CAP: usize = 64 * 1024;
const DEFAULT_TIMEOUT: &str = "10m";

pub(super) async fn execute(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    match call.name.as_str() {
        "host.run" => run(app, ctx, call).await,
        "prompt" => prompt(app, ctx, call).await,
        _ => Err(anyhow!("unknown call {}", call.name)),
    }
}

#[derive(Deserialize)]
struct RunArgs {
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, Json>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    timeout: Option<String>,
}

/// An environment value as the program sees it: strings as they are, other values as JSON.
fn env_value(value: &Json) -> String {
    match value {
        Json::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Variables a script may not set by exact name, beside [`FORBIDDEN_PREFIXES`].
const FORBIDDEN_ENV: &[&str] = &[
    // Which program a name finds, and shell startup, options and traces that run code.
    "PATH",
    "ENV",
    "SHELLOPTS",
    "PS4",
    "ZDOTDIR",
    "FPATH",
    "GCONV_PATH",
    // Where programs read their configuration (Git's aliases and hooks, Python's user site).
    "HOME",
    "XDG_CONFIG_HOME",
    "XDG_CONFIG_DIRS",
    // Interpreters' startup options and module paths.
    "JAVA_TOOL_OPTIONS",
    "_JAVA_OPTIONS",
    "JDK_JAVA_OPTIONS",
    "CLASSPATH",
    "PHPRC",
    "PHP_INI_SCAN_DIR",
    // Commands other programs run.
    "EDITOR",
    "VISUAL",
    "PAGER",
    "SSH_ASKPASS",
    "MAKEFLAGS",
];

/// Families of the same: the dynamic loader, Bash (startup file, options, exported
/// functions), interpreters, and Git, whose variables name commands and configuration.
const FORBIDDEN_PREFIXES: &[&str] = &[
    "LD_", "DYLD_", "BASH", "PYTHON", "NODE_", "NPM_", "PERL", "RUBY", "GEM_", "BUNDLE_", "LUA_",
    "GIT_",
];

/// Environment variables a script may not set: they change which program runs or what it
/// loads or executes beside its own code, which would get around the exact-program
/// allowlist. A deny list covers the common shells and interpreters, not every program's
/// own variables: an allowed program must not take commands from other variables.
fn forbidden_env(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    FORBIDDEN_ENV.contains(&upper.as_str())
        || FORBIDDEN_PREFIXES
            .iter()
            .any(|prefix| upper.starts_with(prefix))
}

/// The allowlisted program as an absolute path, found before the script's environment
/// applies: an absolute entry as it is, a bare name on the daemon's own PATH (absolute
/// directories only, so neither the working directory nor a script-chosen PATH decides it).
fn program(command: &str) -> Result<PathBuf> {
    let path = std::path::Path::new(command);
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }
    if command.contains('/') {
        bail!("host command {command:?} must be a bare program name or an absolute path");
    }
    let search = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&search)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(command))
        .find(|candidate| crate::runtime::is_executable(candidate))
        .ok_or_else(|| anyhow!("host command {command:?} is not on the daemon's PATH"))
}

/// The program `host.run` may execute for `args`: allowlisted, with an environment that
/// cannot change which program runs. A dry run checks the same.
fn allowed_program(ctx: &RunContext, args: &RunArgs) -> Result<PathBuf> {
    require(
        ctx.host_commands.contains(&args.command),
        &format!("host_commands: {}", args.command),
    )?;
    if let Some(name) = args.env.keys().find(|name| forbidden_env(name)) {
        bail!("host.run may not set {name}: it changes which program runs or what it loads");
    }
    program(&args.command)
}

/// `host.run`'s checks before its effect, for a dry run.
pub(super) fn authorize(ctx: &RunContext, call: &Call) -> Result<()> {
    if call.name == "host.run" {
        allowed_program(ctx, &decode(call)?)?;
    }
    Ok(())
}

async fn run(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: RunArgs = decode(call)?;
    let program = allowed_program(ctx, &args)?;
    let timeout =
        crate::config::timer_trigger::duration(args.timeout.as_deref().unwrap_or(DEFAULT_TIMEOUT))
            .map_err(|error| anyhow!("timeout: {error:#}"))?;
    let project = project(app, ctx).await?;
    let cwd = match args.cwd.as_deref() {
        None | Some("") => PathBuf::from(crate::config::expand(&project.dir)),
        Some(selector) => PathBuf::from(record(app, &project, selector)?.path),
    };
    let mut command = tokio::process::Command::new(program);
    command
        .args(&args.args)
        .envs(args.env.iter().map(|(key, value)| (key, env_value(value))))
        .current_dir(&cwd);
    done(execute_command(command, Duration::from_secs(timeout)).await?)
}

/// Runs `command` in its own process group to its end or `timeout`, keeping the first
/// [`OUTPUT_CAP`] bytes of each stream and draining the rest (`crate::process`). On timeout
/// the whole group is killed, so a script's own children do not outlive it.
pub(super) async fn execute_command(
    mut command: tokio::process::Command,
    timeout: Duration,
) -> Result<values::CommandResult> {
    let limits = CaptureLimits {
        stdout: OUTPUT_CAP,
        stderr: OUTPUT_CAP,
    };
    let output = match crate::process::run_bounded(&mut command, timeout, limits).await {
        Ok(output) => output,
        Err(error) if error.is::<TimedOut>() => {
            return Ok(values::CommandResult {
                ok: false,
                code: -1,
                stdout: String::new(),
                stderr: format!("timed out after {}s", timeout.as_secs()),
            });
        }
        Err(error) => return Err(error.context("running the command")),
    };
    Ok(values::CommandResult {
        ok: output.status.success(),
        code: output.status.code().map_or(-1, i64::from),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

#[derive(Deserialize)]
struct PromptArgs {
    name: String,
    #[serde(default)]
    vars: BTreeMap<String, Json>,
}

/// A variable as prompt text: strings as they are, cards by key, agents and worktrees by
/// name, tasks and runs by ID, lists joined with `, `, other values as JSON.
fn var_text(value: &Json) -> String {
    match value {
        Json::String(text) => text.clone(),
        Json::Array(items) => items.iter().map(var_text).collect::<Vec<_>>().join(", "),
        Json::Object(map) => {
            let field = |name: &str| map.get(name).and_then(Json::as_str).unwrap_or_default();
            match map.get("$ref").and_then(Json::as_str) {
                Some("card") if !field("key").is_empty() => field("key").to_owned(),
                Some("agent") if !field("name").is_empty() => field("name").to_owned(),
                Some(_) if !field("id").is_empty() => field("id").to_owned(),
                _ => value.to_string(),
            }
        }
        other => other.to_string(),
    }
}

/// The Library prompt `name` (names are unique), when it is shared or the run's project's.
async fn prompt(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: PromptArgs = decode(call)?;
    let project = project(app, ctx).await?;
    let config = app.config_authority.read_config().await;
    let item = config
        .library
        .iter()
        .find(|item| item.kind == LibraryItemKind::Prompt && item.name == args.name)
        .filter(|item| {
            item.project.is_empty() || item.project == project.name || item.project == project.id
        })
        .ok_or_else(|| {
            anyhow!(
                "no Library prompt {} in project {}",
                args.name,
                project.name
            )
        })?;
    let text = item.text.clone();
    drop(config);
    let mut vars: BTreeMap<String, String> = args
        .vars
        .iter()
        .map(|(key, value)| (key.clone(), var_text(value)))
        .collect();
    vars.entry("project".to_owned()).or_insert(project.name);
    done(crate::prompt::render_vars(&text, &vars))
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
