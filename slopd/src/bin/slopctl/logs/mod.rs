//! Daemon log options, the local source command, and line rendering.
//! `stream` owns the reader, its bounded queue, and child cancellation/reaping.

use crate::shared::application_paths::Mode;
use serde_json::json;
use std::io::{self, Write};
use std::process::{Command as ProcessCommand, Stdio};

mod stream;

pub(crate) const DEFAULT_LOG_LINES: usize = 200;
pub(crate) const MAX_LOG_LINES: usize = 100_000;
const DAEMON_UNIT_ENV: &str = "SLOPWORLD_DAEMON_UNIT";
/// The `source` of structured lines.
const SOURCE: &str = "daemon";

#[derive(Clone, Copy, Debug, clap::Args)]
#[group(id = "log-options", multiple = true)]
#[command(
    after_help = "Defaults to the last 200 lines. --json emits one object per line.\nReads the user journal (SLOPWORLD_DAEMON_UNIT), or Docker logs in sidecar mode (SLOPD_CONTAINER)."
)]
pub(crate) struct LogsArgs {
    /// Maximum recent lines
    #[arg(short = 'n', long, default_value_t = DEFAULT_LOG_LINES, value_parser = parse_log_lines)]
    lines: usize,
    /// Keep reading appended lines
    #[arg(short = 'f', long)]
    follow: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LogsOptions {
    pub(crate) mode: Mode,
    pub(crate) lines: usize,
    pub(crate) follow: bool,
}

pub(crate) fn run_logs(options: LogsOptions, json: bool) -> Result<(), String> {
    stream::run(options, json)
}

impl LogsOptions {
    pub(crate) fn from_args(args: LogsArgs, mode: Mode) -> Self {
        Self {
            mode,
            lines: args.lines,
            follow: args.follow,
        }
    }
}

#[cfg(test)]
pub(crate) fn parse_logs_args(args: &[String]) -> Result<LogsOptions, String> {
    let mut command = vec!["logs".into()];
    command.extend_from_slice(args);
    match super::cli::parse_command(&command)? {
        super::cli::Command::Logs { options } => Ok(options),
        _ => Err("expected logs options".into()),
    }
}

fn parse_log_lines(value: &str) -> Result<usize, String> {
    let lines = value
        .parse::<usize>()
        .map_err(|_error| format!("--lines is not a positive number: {value}"))?;
    if lines == 0 || lines > MAX_LOG_LINES {
        return Err(format!(
            "--lines must be between 1 and {MAX_LOG_LINES}: {value}"
        ));
    }
    Ok(lines)
}

fn daemon_unit() -> String {
    std::env::var(DAEMON_UNIT_ENV)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "slopd.service".to_string())
}

pub(crate) fn source_command(options: LogsOptions) -> ProcessCommand {
    let mut command = match options.mode {
        Mode::Sidecar => {
            let mut command = ProcessCommand::new("docker");
            command
                .args(["logs", "--tail"])
                .arg(options.lines.to_string());
            if options.follow {
                command.arg("--follow");
            }
            command.arg(
                std::env::var("SLOPD_CONTAINER")
                    .ok()
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| "slopd".into()),
            );
            command
        }
        Mode::Native => {
            let mut command = ProcessCommand::new("journalctl");
            command
                .args(["--user", "--no-pager", "--output=short-iso", "--lines"])
                .arg(options.lines.to_string())
                .arg("--unit")
                .arg(daemon_unit());
            if options.follow {
                command.arg("--follow");
            }
            command
        }
    };
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    command
}

pub(crate) fn clean_log_line(mut line: String) -> String {
    if line.ends_with('\n') {
        line.pop();
    }
    if line.ends_with('\r') {
        line.pop();
    }
    line
}

pub(crate) fn write_log_line<W: Write>(output: &mut W, line: &str, json: bool) -> io::Result<()> {
    if json {
        let value = json!({ "source": SOURCE, "line": line });
        let encoded = serde_json::to_string(&value).map_err(|e| io::Error::other(e.to_string()))?;
        writeln!(output, "{}", crate::format::json_safe(&encoded))
    } else {
        writeln!(output, "{}", crate::format::plain(line))
    }
}
