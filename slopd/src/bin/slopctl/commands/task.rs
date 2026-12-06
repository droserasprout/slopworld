//! Task requests, inbox argument schema/filtering, and terminal-result waits.
//! `cli` owns task subcommands and task-ID resolution.

use super::super::TASK_WAIT_INTERVAL;
use super::super::format::{emit, print_json, print_task};
use super::super::http::{Endpoint, FailureKind, RequestError, TIMEOUTS, request, send};
use super::common::encode_component;
use crate::shared::protocol::{enums::task_status, routes};
use serde_json::{Value, json};
use std::thread;
use std::time::{Duration, Instant};

pub(crate) const TASK_ID_ENV: &str = "SLOPWORLD_TASK_ID";
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum UpdateAction {
    Accept,
    Progress,
    Finish,
    Fail,
}

impl UpdateAction {
    fn status(&self) -> &'static str {
        match self {
            Self::Accept => "accepted",
            Self::Progress => "working",
            Self::Finish => "done",
            Self::Fail => "failed",
        }
    }
}
pub(super) fn run_delegate(
    endpoint: &Endpoint,
    session: &str,
    json: bool,
    to: &str,
    body: &str,
    card: Option<&str>,
) -> Result<(), String> {
    let target = super::board::attachment_target(endpoint, session, card)?;
    let v = request(
        endpoint,
        session,
        "POST",
        routes::TASKS,
        Some(json!({ "to": to, "body": body })),
    )?;
    emit(&v, json);
    print_wait_hint(&v, json);
    super::board::attach_created(endpoint, session, target, &v)
}

pub(super) fn print_wait_hint(v: &Value, json: bool) {
    if json {
        return;
    }
    if let Some(id) = v
        .get("task")
        .and_then(|task| task.get("id"))
        .and_then(Value::as_str)
    {
        println!("next     slopctl task wait {id}");
    }
}

pub(super) fn run_inbox(
    endpoint: &Endpoint,
    session: &str,
    json: bool,
    filter: &InboxFilter,
) -> Result<(), String> {
    let v = request(endpoint, session, "GET", routes::TASKS, None)?;
    let tasks = filter.apply(&v, session);
    if json {
        print_json(&Value::Array(tasks.into_iter().cloned().collect()));
    } else if tasks.is_empty() {
        // Use stderr so an empty inbox produces no stdout content.
        eprintln!("no tasks");
    } else {
        tasks.iter().for_each(|t| print_task(t));
    }
    Ok(())
}

pub(super) fn run_task(
    endpoint: &Endpoint,
    session: &str,
    json: bool,
    id: &str,
) -> Result<(), String> {
    let v = request(endpoint, session, "GET", &task_path(id), None)?;
    emit(&v, json);
    Ok(())
}

pub(super) fn run_wait(
    endpoint: &Endpoint,
    session: &str,
    json: bool,
    id: &str,
) -> Result<(), String> {
    let v = wait_for_task(endpoint, session, id, TASK_WAIT_INTERVAL)?;
    emit(&v, json);
    Ok(())
}

/// Longest pause between polls while the daemon is unreachable.
const WAIT_BACKOFF_LIMIT: Duration = Duration::from_secs(15);
/// Interval for repeating an unchanged state on stderr.
const WAIT_HEARTBEAT: Duration = Duration::from_secs(30);

/// Poll until the task reaches a terminal status.
///
/// Tasks survive daemon restarts, so the wait outlives passing outages once the
/// endpoint has answered: connection failures, timeouts, gateway errors and daemon 5xx
/// back off and retry. Any HTTP reply counts as an answer, so a first poll that meets
/// a restarting daemon's 503 or a gateway's 502 keeps waiting. An endpoint that never
/// answered (wrong URL, daemon not running) fails at once. A rejected credential re-reads the endpoint descriptor, because the
/// daemon rewrites it when the token rotates. Other daemon refusals end the wait.
pub(crate) fn wait_for_task(
    endpoint: &Endpoint,
    session: &str,
    id: &str,
    interval: Duration,
) -> Result<Value, String> {
    let path = task_path(id);
    let mut endpoint = endpoint.clone();
    let mut progress = WaitProgress::new(id);
    let mut failures: u32 = 0;
    let mut contacted = false;
    loop {
        let pause = match send(&endpoint, session, "GET", &path, None, TIMEOUTS) {
            Ok(v) => {
                failures = 0;
                contacted = true;
                let status = task_status(&v)?;
                if is_terminal(status) {
                    return Ok(v);
                }
                progress.report(status, None);
                interval
            }
            Err(error) if error.kind == FailureKind::Unauthorized => {
                endpoint = rotated(&endpoint, &error.message, interval)?;
                continue;
            }
            Err(error) if error.kind == FailureKind::Unavailable => {
                // Before any answer this is a configuration problem, not an outage.
                contacted |= error.answered;
                if !contacted {
                    return Err(error.message);
                }
                failures = failures.saturating_add(1);
                progress.report("daemon unreachable", Some(&error.message));
                // A restarted daemon may listen elsewhere; follow its descriptor.
                if let Some(Ok(reloaded)) = endpoint.reload()
                    && (reloaded.url != endpoint.url || reloaded.token != endpoint.token)
                {
                    endpoint = reloaded;
                    continue;
                }
                backoff(interval, failures)
            }
            Err(error) => return Err(progress.refused(error)),
        };
        thread::sleep(pause);
    }
}

fn task_path(id: &str) -> String {
    routes::TASK.replace(":id", &encode_component(id))
}

/// Descriptor re-reads after a 401 before the refusal is final. The daemon publishes
/// a rotated token before it rewrites the descriptor, so a poll can land in between.
const ROTATION_REREADS: u32 = 20;
const ROTATION_PAUSE_LIMIT: Duration = Duration::from_millis(500);

/// The endpoint from a re-read descriptor whose credential changed, or the refusal
/// once the descriptor stayed unchanged for the bounded rotation window.
fn rotated(endpoint: &Endpoint, refusal: &str, interval: Duration) -> Result<Endpoint, String> {
    for attempt in 0..ROTATION_REREADS {
        if attempt > 0 {
            thread::sleep(interval.min(ROTATION_PAUSE_LIMIT));
        }
        let Some(reloaded) = endpoint.reload() else {
            return Err(refusal.to_owned());
        };
        // A descriptor caught mid-rewrite reads as unchanged until the next attempt.
        let Ok(reloaded) = reloaded else { continue };
        if reloaded.token != endpoint.token || reloaded.url != endpoint.url {
            eprintln!(
                "The daemon credential changed. Reloaded the endpoint descriptor and kept waiting."
            );
            return Ok(reloaded);
        }
    }
    Err(refusal.to_owned())
}

fn backoff(interval: Duration, failures: u32) -> Duration {
    let doubled = interval.saturating_mul(1 << failures.min(5));
    doubled.min(WAIT_BACKOFF_LIMIT.max(interval))
}

/// Stderr reporting for one wait: changes immediately, unchanged states on a heartbeat.
struct WaitProgress<'a> {
    id: &'a str,
    started: Instant,
    reported: String,
    reported_at: Instant,
    /// The last task status the daemon returned.
    seen: Option<String>,
}

impl<'a> WaitProgress<'a> {
    fn new(id: &'a str) -> Self {
        let started = Instant::now();
        Self {
            id,
            started,
            reported: String::new(),
            reported_at: started,
            seen: None,
        }
    }

    /// Report a task status, or an outage when `detail` describes the failure.
    fn report(&mut self, state: &str, detail: Option<&str>) {
        if detail.is_none() {
            self.seen = Some(state.to_owned());
        }
        if state == self.reported && self.reported_at.elapsed() < WAIT_HEARTBEAT {
            return;
        }
        let id = self.id;
        let elapsed = self.started.elapsed().as_secs();
        // Show progress during long waits without adding diagnostics to the final JSON.
        match detail {
            None => eprintln!(
                "Waiting for task {id}: {state} ({elapsed} s elapsed). The wait is active. Do not poll status separately."
            ),
            Some(detail) => eprintln!(
                "Waiting for task {id}: {state} ({detail}; {elapsed} s elapsed). Still waiting; tasks survive daemon restarts."
            ),
        }
        state.clone_into(&mut self.reported);
        self.reported_at = Instant::now();
    }

    /// A missing task that was seen earlier was removed by a participant mid-wait.
    fn refused(&self, error: RequestError) -> String {
        match (&self.seen, error.kind) {
            (Some(status), FailureKind::Refused(404)) => format!(
                "task {} was removed while waiting; its last seen status was {status}: {}",
                self.id, error.message
            ),
            _ => error.message,
        }
    }
}

fn task_status(v: &Value) -> Result<&str, String> {
    v.get("task")
        .ok_or_else(|| "response is missing task".to_string())?
        .get("status")
        .and_then(Value::as_str)
        .ok_or_else(|| "response task is missing status".to_string())
}

/// Unknown statuses from a newer daemon count as unfinished, so waits keep going.
fn is_terminal(status: &str) -> bool {
    matches!(
        status,
        task_status::DONE | task_status::FAILED | task_status::CANCELED
    )
}

#[cfg(test)]
pub(crate) fn task_is_terminal(v: &Value) -> Result<bool, String> {
    task_status(v).map(is_terminal)
}

pub(super) fn run_update(
    endpoint: &Endpoint,
    session: &str,
    json: bool,
    action: &UpdateAction,
    id: &str,
    note: Option<&str>,
) -> Result<(), String> {
    let v = request(
        endpoint,
        session,
        "POST",
        &task_path(id),
        Some(json!({ "status": action.status(), "note": note })),
    )?;
    emit(&v, json);
    Ok(())
}

pub(super) fn run_followup(
    endpoint: &Endpoint,
    session: &str,
    json_output: bool,
    id: &str,
    body: &str,
) -> Result<(), String> {
    let value = request(
        endpoint,
        session,
        "POST",
        &routes::TASK_FOLLOWUP.replace(":id", &encode_component(id)),
        Some(json!({"body": body})),
    )?;
    emit(&value, json_output);
    Ok(())
}
pub(super) fn run_cancel(
    endpoint: &Endpoint,
    session: &str,
    json_output: bool,
    id: &str,
) -> Result<(), String> {
    let value = request(
        endpoint,
        session,
        "POST",
        routes::TASKS_CANCEL,
        Some(json!({"ids": [id]})),
    )?;
    emit(&value, json_output);
    batch_succeeded(&value)?;
    // A single-ID cancel names one task, so an absent one is an error, not a no-op.
    let listed = |field: &str| {
        value
            .get(field)
            .and_then(Value::as_array)
            .is_some_and(|ids| ids.iter().any(|item| item.as_str() == Some(id)))
    };
    if listed("absent") {
        return Err(format!("task {id} not found"));
    }
    if listed("unchanged") && !json_output {
        eprintln!("task {id} was already canceled");
    }
    Ok(())
}

pub(super) fn run_remove(
    endpoint: &Endpoint,
    session: &str,
    json: bool,
    id: &str,
) -> Result<(), String> {
    let v = request(endpoint, session, "DELETE", &task_path(id), None)?;
    emit(&v, json);
    Ok(())
}

pub(super) fn run_prune(
    endpoint: &Endpoint,
    session: &str,
    json: bool,
    all: bool,
) -> Result<(), String> {
    let path = if all {
        format!("{}?all=true", routes::TASKS)
    } else {
        routes::TASKS.to_string()
    };
    let v = request(endpoint, session, "DELETE", &path, None)?;
    if json {
        print_json(&v);
    } else {
        println!(
            "removed {}",
            v.get("removed").and_then(Value::as_u64).unwrap_or(0)
        );
    }
    batch_succeeded(&v)
}

pub(crate) fn batch_succeeded(value: &Value) -> Result<(), String> {
    let failed = value
        .get("failed")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let unattempted = value
        .get("unattempted")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    if failed == 0 && unattempted == 0 {
        return Ok(());
    }
    let committed = value
        .get("committed")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let failures = value
        .get("failed")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|item| {
            format!(
                "{}: {}",
                item["id"].as_str().unwrap_or("unknown"),
                item["error"].as_str().unwrap_or("write failed")
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    let pending = value
        .get("unattempted")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    Err(format!(
        "Task batch partially completed: {committed} committed, {failed} failed, {unattempted} unattempted. Failed: {failures}. Not attempted: {pending}. Retry the request to continue."
    ))
}

#[derive(Debug, Default, PartialEq, Eq, clap::Args)]
pub(crate) struct InboxFilter {
    #[arg(long)]
    pub(crate) all: bool,
    #[arg(long)]
    pub(crate) sent: bool,
    #[arg(long)]
    pub(crate) received: bool,
    #[arg(long, value_parser = [
        task_status::QUEUED,
        task_status::ACCEPTED,
        task_status::WORKING,
        task_status::DONE,
        task_status::FAILED,
        task_status::CANCELED,
    ])]
    pub(crate) status: Option<String>,
}

impl InboxFilter {
    fn keeps(&self, task: &Value, me: &str) -> bool {
        let status = task["status"].as_str().unwrap_or("");
        let from_me = task["from"].as_str() == Some(me);
        let to_me = task["to"].as_str() == Some(me);
        // Include both directions when neither flag is set or both flags are set.
        if self.sent != self.received && ((self.sent && !from_me) || (self.received && !to_me)) {
            return false;
        }
        match &self.status {
            Some(want) => status == want,
            // Omit terminal tasks by default. They remain available by ID.
            None => self.all || !matches!(status, "done" | "failed" | "canceled"),
        }
    }

    /// Filter tasks and sort them from newest to oldest.
    pub(crate) fn apply<'a>(&self, v: &'a Value, me: &str) -> Vec<&'a Value> {
        let mut tasks: Vec<&Value> = v
            .get("tasks")
            .and_then(Value::as_array)
            .map(|t| t.iter().filter(|t| self.keeps(t, me)).collect())
            .unwrap_or_default();
        tasks.sort_by_key(|t| std::cmp::Reverse(t["created_ms"].as_u64().unwrap_or(0)));
        tasks
    }
}

pub(crate) fn task_id_from_env() -> Option<String> {
    std::env::var(TASK_ID_ENV)
        .ok()
        .filter(|id| !id.trim().is_empty())
}
