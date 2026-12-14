//! Peer, status, and sanitized sandbox diagnostics for the selected caller.

use super::super::HOST;
use super::super::format::{print_json, print_status};
use super::super::http::{Endpoint, StatusScope, daemon_answered, request, status_value};
use super::common::encode_component;
use crate::shared::protocol::routes;
use serde_json::{Value, json};
use std::fmt::Write;

pub(super) fn run_peers(endpoint: &Endpoint, session: &str, json: bool) -> Result<(), String> {
    let v = request(endpoint, session, "GET", routes::SESSIONS, None)?;
    if json {
        print_json(&json!(peer_names(&v)));
    } else {
        out!("{}", render_peers(&v, session));
    }
    Ok(())
}

#[expect(clippy::expect_used, reason = "formatting into a String cannot fail")]
fn render_peers(v: &Value, session: &str) -> String {
    let mut out = String::new();
    for name in peer_names(v) {
        let mark = if name == session { " (you)" } else { "" };
        writeln!(out, "{name}{mark}").expect("writing to a String cannot fail");
    }
    out
}

/// Print the report either way; exit non-zero when the daemon did not answer, so scripts
/// and the container healthcheck (`--check`) can rely on the status.
pub(super) fn run_status(
    endpoint: &Endpoint,
    session: &str,
    json: bool,
    scope: StatusScope,
) -> Result<(), String> {
    let v = status_value(endpoint, session, scope);
    if json {
        print_json(&v);
    } else {
        print_status(&v);
    }
    if daemon_answered(&v) {
        Ok(())
    } else {
        Err("the daemon did not answer".into())
    }
}

pub(super) fn run_sandbox_inspect(
    endpoint: &Endpoint,
    session: &str,
    json: bool,
    name: &str,
) -> Result<(), String> {
    let v = request(
        endpoint,
        session,
        "GET",
        &format!("{}/{}/sandbox", routes::SESSIONS, encode_component(name)),
        None,
    )?;
    if json {
        print_json(&v);
    } else {
        print_sandbox(&v);
    }
    Ok(())
}

fn print_sandbox(v: &Value) {
    out!("{}", render_sandbox(v));
}

#[expect(clippy::expect_used, reason = "formatting into a String cannot fail")]
fn render_sandbox(v: &Value) -> String {
    let mut out = String::new();
    writeln!(out, "session   {}", v["session"].as_str().unwrap_or("?"))
        .expect("writing to a String cannot fail");
    if v["host"].as_bool().unwrap_or(false) {
        writeln!(out, "sandbox   not applicable (host terminal)")
            .expect("writing to a String cannot fail");
        return out;
    }
    if let Some(plan) = v.get("plan").filter(|plan| !plan.is_null()) {
        for section in [
            "limits",
            "pasta",
            "launcher",
            "bwrap",
            "descriptor",
            "environment",
            "mounts",
            "command",
        ] {
            // Only launches with secrets have a launcher and descriptor options.
            let optional = matches!(section, "launcher" | "descriptor");
            if optional && plan[section].as_array().is_none_or(Vec::is_empty) {
                continue;
            }
            writeln!(out, "{section}:").expect("writing to a String cannot fail");
            if let Some(args) = plan[section].as_array() {
                if args.is_empty() {
                    writeln!(out, "  (none)").expect("writing to a String cannot fail");
                } else {
                    for line in option_lines(args) {
                        writeln!(out, "  {line}").expect("writing to a String cannot fail");
                    }
                }
            }
        }
    } else {
        writeln!(out, "plan      no saved sandbox launch")
            .expect("writing to a String cannot fail");
    }
    let live = &v["live"];
    writeln!(
        out,
        "live      {}",
        live["status"].as_str().unwrap_or("unknown")
    )
    .expect("writing to a String cannot fail");
    if let Some(pid) = live["pane_pid"].as_u64() {
        writeln!(out, "pane pid  {pid}").expect("writing to a String cannot fail");
    }
    writeln!(
        out,
        "compare   {}",
        v["comparison"].as_str().unwrap_or("unknown")
    )
    .expect("writing to a String cannot fail");
    // The host replaced these files since launch; their binds no longer hold in the sandbox.
    for path in v["lapsed"].as_array().into_iter().flatten() {
        writeln!(
            out,
            "lapsed    {} (replaced on the host; restart the agent to bind it again)",
            path.as_str().unwrap_or("?")
        )
        .expect("writing to a String cannot fail");
    }
    if let Some(processes) = live["processes"].as_array() {
        for process in processes {
            let pid = process["pid"].as_u64().unwrap_or(0);
            let ppid = process["ppid"].as_u64().unwrap_or(0);
            writeln!(
                out,
                "process   {pid} (parent {ppid}){}",
                process_args(&process["argv"])
            )
            .expect("writing to a String cannot fail");
        }
    }
    out
}

/// One line per option and the values that follow it, so `--ro-bind SRC DEST` reads as one.
/// bwrap's `--perms` and `--size` modify the next operation and share its line.
fn option_lines(args: &[Value]) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut modifier = false;
    for arg in args {
        let text = arg.as_str().unwrap_or(HIDDEN_ARG);
        let quoted = shell_quote(text);
        match lines.last_mut() {
            Some(line) if modifier || !text.starts_with('-') => {
                // A modifier's value arrives first; the option after it closes the modifier.
                if text.starts_with('-') {
                    modifier = false;
                }
                line.push(' ');
                line.push_str(&quoted);
            }
            _ => lines.push(quoted),
        }
        if matches!(text, "--perms" | "--size") {
            modifier = true;
        }
    }
    lines
}

/// The daemon hides every live argument but a few fixed flags: show those and count the rest.
#[expect(clippy::expect_used, reason = "formatting into a String cannot fail")]
fn process_args(argv: &Value) -> String {
    let argv = argv.as_array().map(Vec::as_slice).unwrap_or_default();
    let shown: Vec<String> = argv
        .iter()
        .filter_map(Value::as_str)
        .filter(|arg| *arg != HIDDEN_ARG)
        .map(shell_quote)
        .collect();
    let hidden = argv.len() - shown.len();
    let mut out = String::new();
    if !shown.is_empty() {
        out.push_str("  ");
        out.push_str(&shown.join(" "));
    }
    if hidden > 0 {
        write!(out, "  [{hidden} hidden]").expect("writing to a String cannot fail");
    }
    out
}

/// The daemon's placeholder for an argument it will not show.
const HIDDEN_ARG: &str = "<arg>";

fn shell_quote(value: &str) -> String {
    if !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_./:@%+=,-".contains(&byte))
    {
        return value.to_string();
    }
    let escaped: String = value
        .chars()
        .flat_map(|ch| {
            if ch.is_control() {
                ch.escape_default().collect::<Vec<_>>()
            } else {
                vec![ch]
            }
        })
        .collect();
    format!("'{}'", escaped.replace('\'', "'\\''"))
}

/// Extract session names, include host, then sort and deduplicate for display.
pub(crate) fn peer_names(v: &Value) -> Vec<&str> {
    let mut names: Vec<&str> = v
        .get("sessions")
        .and_then(Value::as_array)
        .map(|s| s.iter().filter_map(|s| s["name"].as_str()).collect())
        .unwrap_or_default();
    // Add the host mailbox explicitly because it has no session entry.
    names.push(HOST);
    names.sort_unstable();
    names.dedup();
    names
}

#[cfg(test)]
#[path = "diagnostics_tests.rs"]
mod tests;
