//! Check run requests: start, list, and print a log. The daemon owns which checks a change
//! needs, the sandbox and the verdicts; `--wait` polls the run list until they end.

use super::super::format::{plain, print_json};
use super::super::http::{Endpoint, request};
use super::common::encode_component;
use crate::shared::protocol::routes;
use serde_json::{Value, json};
use std::fmt::Write;
use std::time::Duration;

const POLL: Duration = Duration::from_secs(2);

#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
pub(crate) enum CheckArgs {
    /// Run the project's checks on a worktree, each in a sandbox, one at a time
    #[command(
        after_help = "Without --check, only the checks whose paths the worktree's changes touch run.\nChecks run in a sandbox with no daemon credential and no network unless the check enables it; a check that changes tracked files fails.\nWithout --wait the command returns once the runs are queued; follow them with `slopctl check list`."
    )]
    Run {
        /// Project name; an agent's own project by default
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        project: Option<String>,
        /// Worktree ID or name; an agent's own worktree by default
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        worktree: Option<String>,
        /// Run this check even if the changes do not need it
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        check: Option<String>,
        /// Wait for the runs to end; fails unless every one passes
        #[arg(long)]
        wait: bool,
    },
    /// List recent check runs, newest first
    List {
        /// Project name; an agent's own project by default
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        project: Option<String>,
        /// Only this worktree's runs
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        worktree: Option<String>,
    },
    /// Print a run's output (the end of a long log)
    Log {
        /// Run ID, from `check run` or `check list`
        run: String,
    },
}

pub(super) fn run(
    endpoint: &Endpoint,
    session: &str,
    json_output: bool,
    args: CheckArgs,
) -> Result<(), String> {
    match args {
        CheckArgs::Run {
            project,
            worktree,
            check,
            wait,
        } => start(
            endpoint,
            session,
            json_output,
            &project.unwrap_or_default(),
            &worktree.unwrap_or_default(),
            &check.unwrap_or_default(),
            wait,
        ),
        CheckArgs::List { project, worktree } => {
            let value = request(
                endpoint,
                session,
                "GET",
                &list_url(&project.unwrap_or_default(), &worktree.unwrap_or_default()),
                None,
            )?;
            if json_output {
                print_json(&value);
            } else {
                out!("{}", render_runs(runs(&value)));
            }
            Ok(())
        }
        CheckArgs::Log { run } => {
            let url = routes::CHECK_LOG.replace(":id", &encode_component(&run));
            let value = request(endpoint, session, "GET", &url, None)?;
            if json_output {
                print_json(&value);
                return Ok(());
            }
            if value.get("truncated").and_then(Value::as_bool) == Some(true) {
                out!("(earlier output left out)");
            }
            out!("{}", plain(text(&value, "text").trim_end_matches('\n')));
            Ok(())
        }
    }
}

fn list_url(project: &str, worktree: &str) -> String {
    format!(
        "{}?project={}&worktree={}",
        routes::CHECKS,
        encode_component(project),
        encode_component(worktree)
    )
}

fn start(
    endpoint: &Endpoint,
    session: &str,
    json_output: bool,
    project: &str,
    worktree: &str,
    check: &str,
    wait: bool,
) -> Result<(), String> {
    let body = json!({"project": project, "worktree": worktree, "check": check});
    let reply = request(endpoint, session, "POST", routes::CHECKS, Some(body))?;
    let started = runs(&reply);
    if !wait {
        if json_output {
            print_json(&reply);
        } else {
            out!("{}", render_started(&reply));
        }
        return Ok(());
    }
    let ids: Vec<&str> = started.iter().map(|run| text(run, "id")).collect();
    let finished = loop {
        let listed = request(endpoint, session, "GET", &list_url(project, ""), None)?;
        let mine: Vec<Value> = runs(&listed)
            .into_iter()
            .filter(|run| ids.contains(&text(run, "id")))
            .collect();
        if mine.len() == ids.len() && mine.iter().all(terminal) {
            break mine;
        }
        std::thread::sleep(POLL);
    };
    if json_output {
        print_json(&json!({"runs": finished, "not_needed": reply.get("not_needed")}));
    } else {
        out!("{}", render_runs(finished.clone()));
    }
    let failed: Vec<String> = finished
        .iter()
        .filter(|run| text(run, "status") != "passed")
        .map(|run| {
            format!(
                "{} {} ({}); see `slopctl check log {}`",
                text(run, "check"),
                text(run, "status"),
                detail(run),
                text(run, "id")
            )
        })
        .collect();
    if failed.is_empty() {
        Ok(())
    } else {
        Err(failed.join("\n"))
    }
}

fn runs(value: &Value) -> Vec<Value> {
    value
        .get("runs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn text<'a>(value: &'a Value, field: &str) -> &'a str {
    value.get(field).and_then(Value::as_str).unwrap_or("")
}

fn terminal(run: &Value) -> bool {
    !matches!(text(run, "status"), "queued" | "running" | "")
}

fn detail(run: &Value) -> String {
    match (text(run, "detail"), run.get("exit").and_then(Value::as_i64)) {
        ("", Some(exit)) => format!("exit {exit}"),
        ("", None) => String::new(),
        (detail, _) => detail.to_owned(),
    }
}

#[expect(clippy::expect_used, reason = "formatting into a String cannot fail")]
fn render_started(reply: &Value) -> String {
    let mut out = String::new();
    for run in runs(reply) {
        writeln!(out, "{}  {}  queued", text(&run, "id"), text(&run, "check"))
            .expect("writing to a String cannot fail");
    }
    let not_needed: Vec<&str> = reply
        .get("not_needed")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !not_needed.is_empty() {
        writeln!(out, "Not needed: {}", not_needed.join(", "))
            .expect("writing to a String cannot fail");
    }
    if runs(reply).is_empty() {
        writeln!(out, "No check needed.").expect("writing to a String cannot fail");
    } else {
        writeln!(out, "Follow them with `slopctl check list`.")
            .expect("writing to a String cannot fail");
    }
    out.trim_end().to_owned()
}

/// One line per run: ID, check, status, the commit it ran on and whether that was a clean
/// tree, then why it failed and whether the branch changed the check's inputs.
#[expect(clippy::expect_used, reason = "formatting into a String cannot fail")]
fn render_runs(runs: Vec<Value>) -> String {
    if runs.is_empty() {
        return "No check runs.".into();
    }
    let mut out = String::new();
    for run in runs {
        let head: String = text(&run, "head").chars().take(7).collect();
        let tree = if text(&run, "tree").is_empty() && !head.is_empty() {
            " dirty"
        } else {
            ""
        };
        let inputs = if run.get("inputs_changed").and_then(Value::as_bool) == Some(true) {
            "  (the branch changed the check itself)"
        } else {
            ""
        };
        let detail = detail(&run);
        let detail = if detail.is_empty() || text(&run, "status") == "passed" {
            String::new()
        } else {
            format!("  {detail}")
        };
        writeln!(
            out,
            "{}  {:<12} {:<11} {head}{tree}{detail}{inputs}",
            text(&run, "id"),
            text(&run, "check"),
            text(&run, "status"),
        )
        .expect("writing to a String cannot fail");
    }
    out.trim_end().to_owned()
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
