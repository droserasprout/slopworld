//! Task requests, inbox argument schema/filtering, and waits for a result or a stall.
//! `cli` owns task subcommands and task-ID resolution.

use super::super::TASK_WAIT_INTERVAL;
use super::super::format::{emit, emit_created, one_line, print_json, print_outcome, task_header};
use super::super::http::{Endpoint, FailureKind, RequestError, TIMEOUTS, Timeouts, request, send};
use super::Exit;
use super::common::encode_component;
use crate::shared::protocol::{enums::task_status, routes};
use serde_json::{Value, json};
use std::thread;
use std::time::{Duration, Instant};

pub(crate) const TASK_ID_ENV: &str = "SLOPWORLD_TASK_ID";

/// One `--result NAME=KIND` declaration: `KIND` is `text`, `int`, `bool`, or `a|b|c` for a
/// choice. The daemon checks names, kinds and choices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResultSpec {
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) choices: Vec<String>,
}

impl ResultSpec {
    pub(crate) fn parse(value: &str) -> Result<Self, String> {
        let (name, kind) = value
            .split_once('=')
            .filter(|(name, kind)| !name.trim().is_empty() && !kind.trim().is_empty())
            .ok_or_else(|| format!("expected NAME=KIND, got {value:?}"))?;
        let name = name.trim().to_owned();
        Ok(if kind.contains('|') {
            Self {
                name,
                kind: "choice".into(),
                choices: kind.split('|').map(|c| c.trim().to_owned()).collect(),
            }
        } else {
            Self {
                name,
                kind: kind.trim().to_owned(),
                choices: Vec::new(),
            }
        })
    }

    pub(crate) fn json(specs: &[Self]) -> Value {
        Value::Array(
            specs
                .iter()
                .map(|spec| json!({"name": spec.name, "kind": spec.kind, "choices": spec.choices}))
                .collect(),
        )
    }
}

/// One `--field NAME=VALUE` of a finish; the value is checked against the declaration.
pub(crate) fn parse_field(value: &str) -> Result<(String, String), String> {
    value
        .split_once('=')
        .filter(|(name, _)| !name.trim().is_empty())
        .map(|(name, value)| (name.trim().to_owned(), value.to_owned()))
        .ok_or_else(|| format!("expected NAME=VALUE, got {value:?}"))
}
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
/// The task an update or `show` acts on. Without `--id`, the caller's one open received
/// task; a durable agent can receive tasks after launch, so SLOPWORLD_TASK_ID alone may
/// name a finished task while a new one waits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TaskRef {
    Id(String),
    /// With nothing open, the launch task from SLOPWORLD_TASK_ID, so a finished task's
    /// result can still be replaced; with several open, the caller must choose.
    Current {
        launch: Option<String>,
    },
}

impl From<&str> for TaskRef {
    fn from(id: &str) -> Self {
        Self::Id(id.to_owned())
    }
}

impl From<String> for TaskRef {
    fn from(id: String) -> Self {
        Self::Id(id)
    }
}

impl TaskRef {
    pub(super) fn resolve(self, endpoint: &Endpoint, session: &str) -> Result<String, String> {
        match self {
            Self::Id(id) => Ok(id),
            Self::Current { launch } => {
                current_task(&open_received(endpoint, session)?, launch.as_deref())
            }
        }
    }
}

/// Unfinished tasks addressed to the caller, newest first.
pub(super) fn open_received(endpoint: &Endpoint, session: &str) -> Result<Vec<Value>, String> {
    let filter = InboxFilter {
        received: true,
        ..InboxFilter::default()
    };
    let v = request(endpoint, session, "GET", &filter.path(), None)?;
    Ok(filter.apply(&v).into_iter().cloned().collect())
}

pub(super) fn current_task(open: &[Value], launch: Option<&str>) -> Result<String, String> {
    match open {
        [] => launch
            .map(str::to_owned)
            .ok_or_else(|| "You have no open task. Pass --id ID.".to_owned()),
        [task] => task["id"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| "The open task has no ID.".to_owned()),
        several => Err(format!(
            "You have {} open tasks: {}. Pass --id ID.",
            several.len(),
            several
                .iter()
                .map(|task| format!(
                    "{} ({}, from {})",
                    task["id"].as_str().unwrap_or("?"),
                    task["status"].as_str().unwrap_or("?"),
                    task["from"].as_str().unwrap_or("?")
                ))
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

pub(super) fn run_delegate(
    endpoint: &Endpoint,
    session: &str,
    json: bool,
    to: &str,
    body: &str,
    card: Option<&str>,
    result: &[ResultSpec],
) -> Result<(), String> {
    let target = super::board_resolve::attachment_target(endpoint, session, card)?;
    let mut message = serde_json::Map::new();
    message.insert("to".into(), json!(to));
    message.insert("body".into(), json!(body));
    if !result.is_empty() {
        message.insert("result".into(), ResultSpec::json(result));
    }
    let message = Value::Object(message);
    let v = request(endpoint, session, "POST", routes::TASKS, Some(message))?;
    emit_created(&v, json);
    super::board_resolve::attach_created(endpoint, session, target, &v)
}

pub(super) fn run_inbox(
    endpoint: &Endpoint,
    session: &str,
    json: bool,
    filter: &InboxFilter,
) -> Result<(), String> {
    let v = request(endpoint, session, "GET", &filter.path(), None)?;
    let tasks = filter.apply(&v);
    if json {
        print_json(&Value::Array(tasks.into_iter().cloned().collect()));
    } else if tasks.is_empty() {
        // Use stderr so an empty inbox produces no stdout content.
        eprintln!("no tasks");
    } else {
        for task in tasks {
            outln!("{}", task_header(task));
            for key in ["body", "note"] {
                if let Some(line) = task
                    .get(key)
                    .and_then(Value::as_str)
                    .and_then(|text| text.lines().next())
                {
                    outln!("  {}", one_line(line));
                }
            }
        }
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
) -> Result<(), Exit> {
    let v = wait_for_task(endpoint, session, id, TASK_WAIT_INTERVAL)?;
    wait_outcome(&v, json, id)
}

fn wait_outcome(v: &Value, json: bool, id: &str) -> Result<(), Exit> {
    match v.get("task").filter(|_| !json) {
        Some(task) => print_outcome(task),
        None => emit(v, json),
    }
    if is_terminal(task_status(v)?) {
        return Ok(());
    }
    Err(Exit {
        status: STALLED_EXIT,
        message: stalled_message(&v["task"], id),
    })
}

/// `task wait` ended without a result: the worker stalled or a dialog holds the recipient.
/// Apart from 1 (the wait failed) and 2 (usage).
pub(crate) const STALLED_EXIT: u8 = 3;

/// What was seen, and what the waiting agent can do about it.
fn stalled_message(task: &Value, id: &str) -> String {
    if let Some(held) = task["recipient_held"].as_str() {
        return format!(
            "Task {id} has no result yet: {held}. Ask the user to answer it in that terminal, \
             then run `slopctl task wait {id}` again."
        );
    }
    let warning = task["worker_warning"].as_str().unwrap_or("worker stalled");
    // A provider's error text often ends its own sentence.
    let warning = warning.trim_end_matches('.');
    format!(
        "Task {id} has no result: {warning}.\n\
         Look at the worker first. Background work it left running may still wake it: then just \
         wait again. Otherwise send `slopctl task followup --id {id} TEXT` and wait again, or \
         run `slopctl task cancel {id}` and spawn a worker from another template."
    )
}

/// Reads in a row, one a second, that must report the same stall before the wait ends: a
/// worker can look idle for a moment while it takes a prompt.
const STALLED_READS: u32 = 10;
/// The same for a dialog, which the user may be answering already.
const HELD_READS: u32 = 30;

/// Consecutive reads of one kind of stall.
#[derive(Default)]
struct Stall {
    held: bool,
    reads: u32,
}

impl Stall {
    /// Count a read; true once the stall has lasted.
    fn lasted(&mut self, v: &Value) -> bool {
        let task = &v["task"];
        if task["stalled"].as_bool() != Some(true) {
            self.reads = 0;
            return false;
        }
        let held = task["recipient_held"].is_string();
        if held != self.held {
            *self = Self { held, reads: 0 };
        }
        self.reads += 1;
        self.reads >= if held { HELD_READS } else { STALLED_READS }
    }
}

const WAIT_BACKOFF_LIMIT: Duration = Duration::from_secs(15);
/// A wait prints changes; between them this rare sign of life, since every line lands in the
/// waiting agent's context.
pub(super) const WAIT_HEARTBEAT: Duration = Duration::from_secs(600);

/// The task once it ended or its stall has lasted. Once the endpoint has answered, outages
/// back off and retry; one that never answered fails at once. A 401 re-reads the descriptor,
/// which token rotation rewrites.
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
    let mut stall = Stall::default();
    loop {
        let pause = match send(&endpoint, session, "GET", &path, None, TIMEOUTS) {
            Ok(v) => {
                failures = 0;
                contacted = true;
                let status = task_status(&v)?;
                if is_terminal(status) {
                    return Ok(v);
                }
                progress.print(&wait_state(&v, status), None);
                if stall.lasted(&v) {
                    return Ok(v);
                }
                interval
            }
            Err(error) if error.kind == FailureKind::Unauthorized => {
                endpoint = rotated(&endpoint, &error.message, interval)?;
                continue;
            }
            Err(error) if error.kind == FailureKind::Unavailable => {
                contacted |= error.answered;
                if !contacted {
                    return Err(error.message);
                }
                failures = failures.saturating_add(1);
                stall = Stall::default();
                progress.print("daemon unreachable", Some(&error.message));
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

/// A recipient held by a dialog is reported at once: the task
/// cannot move until a person answers it, so the waiting parent should tell the user.
pub(crate) fn wait_state(v: &Value, status: &str) -> String {
    match v
        .get("task")
        .and_then(|task| task.get("recipient_held"))
        .and_then(Value::as_str)
    {
        Some(held) => format!("{status}, held: {held}; ask the user to answer it in that terminal"),
        None => v
            .pointer("/task/worker_warning")
            .and_then(Value::as_str)
            .map_or_else(
                || status.to_owned(),
                |warning| format!("{status}, {warning}"),
            ),
    }
}

fn task_path(id: &str) -> String {
    routes::TASK.replace(":id", &encode_component(id))
}

/// The daemon publishes a rotated token before rewriting the descriptor.
const ROTATION_REREADS: u32 = 20;
const ROTATION_PAUSE_LIMIT: Duration = Duration::from_millis(500);

pub(super) fn rotated(
    endpoint: &Endpoint,
    refusal: &str,
    interval: Duration,
) -> Result<Endpoint, String> {
    rotated_before(endpoint, refusal, interval, None)
}

/// [`rotated`], giving up with the refusal once `deadline` passes, so a bounded wait never
/// outlasts its timeout while re-reading the descriptor.
pub(super) fn rotated_before(
    endpoint: &Endpoint,
    refusal: &str,
    interval: Duration,
    deadline: Option<Instant>,
) -> Result<Endpoint, String> {
    for attempt in 0..ROTATION_REREADS {
        if attempt > 0 {
            let mut pause = interval.min(ROTATION_PAUSE_LIMIT);
            if let Some(deadline) = deadline {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                pause = pause.min(left);
            }
            thread::sleep(pause);
        }
        let Some(reloaded) = endpoint.reload() else {
            return Err(refusal.to_owned());
        };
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

pub(super) fn backoff(interval: Duration, failures: u32) -> Duration {
    let doubled = interval.saturating_mul(1 << failures.min(5));
    doubled.min(WAIT_BACKOFF_LIMIT.max(interval))
}

struct WaitProgress<'a> {
    id: &'a str,
    started: Instant,
    reported: String,
    reported_at: Instant,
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

    fn print(&mut self, state: &str, detail: Option<&str>) {
        if let Some(line) = self.report(state, detail) {
            eprintln!("{line}");
        }
    }

    /// The line to print: for a new state, or once a heartbeat has passed.
    fn report(&mut self, state: &str, detail: Option<&str>) -> Option<String> {
        if detail.is_none() {
            self.seen = Some(state.to_owned());
        }
        if state == self.reported && self.reported_at.elapsed() < WAIT_HEARTBEAT {
            return None;
        }
        let id = self.id;
        let elapsed = self.started.elapsed().as_secs();
        let line = match detail {
            None if self.reported.is_empty() => {
                format!("Waiting for task {id}: {state}. Changes print here; do not poll.")
            }
            None => format!("Task {id}: {state} ({elapsed} s elapsed)"),
            Some(detail) => format!(
                "Task {id}: {state} ({detail}; {elapsed} s elapsed). Still waiting; tasks survive daemon restarts."
            ),
        };
        state.clone_into(&mut self.reported);
        self.reported_at = Instant::now();
        Some(line)
    }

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

/// Unknown statuses from a newer daemon count as unfinished.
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

/// What a status update reports beside the status: a note, a reason to skip the checks,
/// and the declared result fields.
pub(super) struct UpdateReport<'a> {
    pub(super) note: Option<&'a str>,
    pub(super) skip_checks: Option<&'a str>,
    pub(super) fields: &'a [(String, String)],
}

pub(super) fn run_update(
    endpoint: &Endpoint,
    session: &str,
    json: bool,
    action: &UpdateAction,
    id: &str,
    report: &UpdateReport<'_>,
) -> Result<(), String> {
    let mut body = serde_json::Map::new();
    body.insert("status".into(), json!(action.status()));
    body.insert("note".into(), json!(report.note));
    if let Some(reason) = report.skip_checks {
        body.insert("skip_checks".into(), json!(reason));
    }
    if !report.fields.is_empty() {
        let fields = report
            .fields
            .iter()
            .map(|(name, value)| (name.clone(), Value::String(value.clone())))
            .collect::<serde_json::Map<_, _>>();
        body.insert("fields".into(), Value::Object(fields));
    }
    let v = request(
        endpoint,
        session,
        "POST",
        &task_path(id),
        Some(Value::Object(body)),
    )?;
    if json {
        print_json(&v);
        return Ok(());
    }
    let task = v
        .get("task")
        .ok_or_else(|| "response is missing task".to_string())?;
    if *action == UpdateAction::Accept {
        emit(&v, false);
        out!("\n{}", reporting(task));
    } else {
        out!("{}", updated(task));
    }
    Ok(())
}

/// What `progress`, `finish` and `fail` print: the caller knows the rest of its task.
fn updated(task: &Value) -> String {
    let mut out = task_header(task);
    out.push('\n');
    if task["status"].as_str() == Some(task_status::CHECKING) {
        out.push_str("Checks are running; a failure comes back as your next message.\n");
    }
    out
}

/// What `task accept` prints after the task: how to report on it, with its ID and declared
/// result fields filled in, and where the rest of the rules are.
pub(super) fn reporting(task: &Value) -> String {
    let id = one_line(task["id"].as_str().unwrap_or("ID"));
    let fields: Vec<String> = task["result"]
        .as_array()
        .into_iter()
        .flatten()
        .map(field_option)
        .collect();
    let (options, required) = if fields.is_empty() {
        (String::new(), "")
    } else {
        (
            format!("{} ", fields.join(" ")),
            "; every field is required",
        )
    };
    format!(
        "Report on this task:\n\
         - `slopctl task progress --id {id} \"NOTE\"` when something worth knowing happens\n\
         - `slopctl task finish --id {id} {options}\"RESULT\"` when it is done{required}\n\
         - `slopctl task fail --id {id} \"REASON\"` when it cannot be done\n\
         If the project checks finished work, a failure comes back as your next message: fix \
         it and finish again.\n\
         If no \"SlopWorld briefing\" is in your context, run `slopctl prime` and follow it.\n"
    )
}

/// `--field NAME='VALUE'`, or `--field NAME='a|b'` for a choice. Choices are the sender's
/// text and agents paste this into a shell, so the value is quoted whole.
fn field_option(field: &Value) -> String {
    let name = field["name"].as_str().unwrap_or("NAME");
    let choices: Vec<&str> = field["choices"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let value = if choices.is_empty() {
        "VALUE".to_owned()
    } else {
        choices.join("|").replace('\'', r"'\''")
    };
    one_line(&format!("--field {name}='{value}'"))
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
        outln!(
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
    /// Also finished tasks
    #[arg(long)]
    pub(crate) all: bool,
    /// Only tasks you sent
    #[arg(long)]
    pub(crate) sent: bool,
    /// Only tasks you received
    #[arg(long)]
    pub(crate) received: bool,
    /// Only tasks with this status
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
    /// The mailbox route. The daemon narrows the direction by identity: the `from`/`to`
    /// labels are fixed at creation and go stale when a participant is renamed.
    /// Both directions are listed when neither flag or both flags are set.
    pub(crate) fn path(&self) -> String {
        match (self.sent, self.received) {
            (true, false) => task_list_path(TaskDirection::Sent),
            (false, true) => task_list_path(TaskDirection::Received),
            _ => routes::TASKS.to_owned(),
        }
    }

    fn keeps(&self, task: &Value) -> bool {
        let status = task["status"].as_str().unwrap_or("");
        match &self.status {
            Some(want) => status == want,
            // Omit terminal tasks by default. They remain available by ID.
            None => self.all || !matches!(status, "done" | "failed" | "canceled"),
        }
    }

    /// Filter tasks and sort them from newest to oldest.
    pub(crate) fn apply<'a>(&self, v: &'a Value) -> Vec<&'a Value> {
        let mut tasks: Vec<&Value> = v
            .get("tasks")
            .and_then(Value::as_array)
            .map(|t| t.iter().filter(|t| self.keeps(t)).collect())
            .unwrap_or_default();
        tasks.sort_by_key(|t| std::cmp::Reverse(t["created_ms"].as_u64().unwrap_or(0)));
        tasks
    }
}

#[derive(Clone, Copy)]
pub(crate) enum TaskDirection {
    Sent,
    Received,
}

/// The caller's tasks in one direction, as the daemon matches them by identity.
pub(crate) fn task_list_path(direction: TaskDirection) -> String {
    let direction = match direction {
        TaskDirection::Sent => "sent",
        TaskDirection::Received => "received",
    };
    format!("{}?direction={direction}", routes::TASKS)
}

pub(crate) fn task_id_from_env() -> Option<String> {
    std::env::var(TASK_ID_ENV)
        .ok()
        .filter(|id| !id.trim().is_empty())
}

#[cfg(test)]
#[path = "task_tests.rs"]
mod tests;

pub(super) fn worker_prompt(
    endpoint: &Endpoint,
    session: &str,
    task: Option<&str>,
) -> Result<(), String> {
    let task = task.ok_or("No launch task")?;
    let reply = post_hook(
        endpoint,
        session,
        &json!({"task":task, "event":"WorkerPrompt"}),
    )?;
    let text = reply
        .get("prompt")
        .and_then(Value::as_str)
        .ok_or("No open worker prompt")?;
    outln!("{text}");
    Ok(())
}

/// Both apps send JSON on stdin. Stop requires JSON even for a no-op.
pub(super) fn hook(endpoint: &Endpoint, session: &str, task: Option<&str>) -> Result<(), String> {
    let input: Value =
        serde_json::from_reader(std::io::stdin().lock()).map_err(|e| e.to_string())?;
    if input.get("hook_event_name").and_then(Value::as_str) == Some("SessionStart")
        && task.is_none()
    {
        return super::prime::run_prime(endpoint, session, false, None);
    }
    let running = if codex_stop(&input) && task.is_some() {
        super::codex_commands::running()
    } else {
        Vec::new()
    };
    let post = |mut body: Value| {
        if let Some(body) = body.as_object_mut() {
            body.insert("running".to_owned(), json!(running));
        }
        post_hook(endpoint, session, &body)
    };
    if let Some(text) = hook_output(&input, task, post)? {
        outln!("{text}");
    }
    Ok(())
}

// Submit holds up the model and Claude cancels it at 30 seconds. Give the
// last message longer to survive an outage. Include HTTP time in both budgets.
fn hook_budget(event: &str) -> Duration {
    Duration::from_secs(if matches!(event, "Stop" | "StopFailure") {
        45
    } else {
        8
    })
}

fn post_hook(endpoint: &Endpoint, session: &str, body: &Value) -> Result<Value, String> {
    let deadline = Instant::now()
        + hook_budget(
            body.get("event")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        );
    let mut endpoint = endpoint.clone();
    let mut failures = 0;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("Worker hook timed out".into());
        }
        let timeouts = Timeouts {
            connect: left.min(Duration::from_secs(2)),
            write: left.min(Duration::from_secs(5)),
            ..TIMEOUTS
        };
        match send(
            &endpoint,
            session,
            "POST",
            routes::WORKER_TURN,
            Some(body.clone()),
            timeouts,
        ) {
            Ok(reply) => return Ok(reply),
            Err(error) if error.kind == FailureKind::Unavailable => {
                let pause = backoff(Duration::from_millis(150), failures);
                if pause >= deadline.saturating_duration_since(Instant::now()) {
                    return Err(error.message);
                }
                thread::sleep(pause);
                failures += 1;
                if let Some(Ok(current)) = endpoint.reload() {
                    endpoint = current;
                }
            }
            Err(error) => return Err(error.message),
        }
    }
}

fn hook_output(
    input: &Value,
    task: Option<&str>,
    post: impl FnOnce(Value) -> Result<Value, String>,
) -> Result<Option<String>, String> {
    let start = input["hook_event_name"] == "SessionStart";
    if start && input["source"] != "compact" {
        return Ok(None);
    }
    let reply = task
        .map(|id| post(hook_request(input, id)))
        .transpose()?
        .unwrap_or_default();
    if start {
        return Ok(reply
            .get("prompt")
            .and_then(Value::as_str)
            .map(str::to_owned));
    }
    if input["hook_event_name"] != "Stop" {
        return Ok(None);
    }
    let decision = match reply.get("retry").and_then(Value::as_str) {
        Some(reason) => json!({"decision":"block","reason":reason}),
        None => json!({}),
    };
    Ok(Some(decision.to_string()))
}

/// Codex names its turns `turn_id`, Claude `prompt_id`.
fn codex_stop(input: &Value) -> bool {
    input["hook_event_name"] == "Stop"
        && input["turn_id"].is_string()
        && input["prompt_id"].is_null()
}

/// The start of the prompt that wakes Claude Code when its background work ends.
const WAKE_PROMPT: &str = "<task-notification>";

fn hook_request(input: &Value, task: &str) -> Value {
    let pending = |key: &str| input[key].as_array().is_some_and(|items| !items.is_empty());
    json!({
        "task":task,
        "turn":input["prompt_id"].as_str().or_else(||input["turn_id"].as_str()).unwrap_or_default(),
        "event":input["hook_event_name"],
        "delivery":uuid::Uuid::new_v4().to_string(),
        "message":input["last_assistant_message"].as_str().unwrap_or_default(),
        "background":pending("background_tasks")
            || pending("session_crons")
            || input["prompt"].as_str().is_some_and(|text| text.starts_with(WAKE_PROMPT)),
        "error":input["error"].as_str().unwrap_or_default(),
    })
}
