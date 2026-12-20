//! `host.run` and `prompt`.
//!
//! `host.run` executes an allowlisted program outside the sandbox: the command must equal
//! an entry of `ctx.host_commands` (the owner's grant narrowed by the flow's limits), runs
//! without a shell (values reach it only as arguments and environment variables), in a
//! worktree of the run's project or the project checkout, with a timeout (default 10m) and
//! each output stream capped at [`OUTPUT_CAP`]. A non-zero exit or a timeout is a value.
//!
//! `prompt` renders a Library prompt (kind `prompt`) with `{{name}}` placeholders, the
//! syntax Library prompts already use (`prompt::render_vars`).
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use serde::Deserialize;
use serde_json::Value as Json;
use tokio::io::{AsyncRead, AsyncReadExt};

use super::args::decode;
use super::worktrees::record;
use super::{done, project, require};
use crate::application::Application;
use crate::config::LibraryItemKind;
use crate::flows::api::call::Call;
use crate::flows::api::values;
use crate::flows::exec::{Executed, RunContext};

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

async fn run(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: RunArgs = decode(call)?;
    require(
        ctx.host_commands.contains(&args.command),
        &format!("host_commands: {}", args.command),
    )?;
    let timeout =
        crate::config::timer_trigger::duration(args.timeout.as_deref().unwrap_or(DEFAULT_TIMEOUT))
            .map_err(|error| anyhow!("timeout: {error:#}"))?;
    let project = project(app, ctx).await?;
    let cwd = match args.cwd.as_deref() {
        None | Some("") => PathBuf::from(crate::config::expand(&project.dir)),
        Some(selector) => PathBuf::from(record(app, &project, selector)?.path),
    };
    let mut command = tokio::process::Command::new(&args.command);
    command
        .args(&args.args)
        .envs(args.env.iter().map(|(key, value)| (key, env_value(value))))
        .current_dir(&cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    done(execute_command(command, Duration::from_secs(timeout)).await?)
}

/// Runs `command` to its end or `timeout`, keeping the first [`OUTPUT_CAP`] bytes of each
/// stream and draining the rest, so a chatty program never blocks on a full pipe.
pub(super) async fn execute_command(
    mut command: tokio::process::Command,
    timeout: Duration,
) -> Result<values::CommandResult> {
    let mut child = command.spawn().context("starting the command")?;
    let stdout = child.stdout.take().context("command stdout")?;
    let stderr = child.stderr.take().context("command stderr")?;
    let finished = async {
        let (stdout, stderr, status) = tokio::join!(capped(stdout), capped(stderr), child.wait());
        (stdout, stderr, status)
    };
    let Ok((stdout, stderr, status)) = tokio::time::timeout(timeout, finished).await else {
        // `kill_on_drop` ends the program with the dropped child; reap it here as well.
        if let Err(error) = child.start_kill() {
            tracing::debug!("killing a timed-out host command: {error}");
        }
        if let Err(error) = child.wait().await {
            tracing::debug!("reaping a timed-out host command: {error}");
        }
        return Ok(values::CommandResult {
            ok: false,
            code: -1,
            stdout: String::new(),
            stderr: format!("timed out after {}s", timeout.as_secs()),
        });
    };
    let status = status.context("waiting for the command")?;
    let code = status.code().map_or(-1, i64::from);
    Ok(values::CommandResult {
        ok: status.success(),
        code,
        stdout: stdout?,
        stderr: stderr?,
    })
}

async fn capped(mut stream: impl AsyncRead + Unpin) -> Result<String> {
    let mut kept = Vec::new();
    // On the heap: two of these inside the command's future would make it large.
    let mut buffer = vec![0_u8; 8192];
    loop {
        let read = stream.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        let room = OUTPUT_CAP.saturating_sub(kept.len());
        kept.extend_from_slice(buffer.get(..read.min(room)).unwrap_or_default());
    }
    Ok(String::from_utf8_lossy(&kept).into_owned())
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
