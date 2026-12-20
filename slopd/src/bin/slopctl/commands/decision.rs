//! Decision requests: list, show, answer, ask, wait and withdraw. Decisions are questions to
//! the user in the Inbox; the daemon owns who may ask, see and answer them, deadlines and
//! the first-answer-wins rule. This module owns the argument schema, the local refusals the
//! CLI can make from what it already read (a missing required comment, an unknown choice),
//! and `wait`, which polls like `task wait` and reports the outcome as an exit status.

use super::super::TASK_WAIT_INTERVAL;
use super::super::format::{age, one_line, print_json, relative};
use super::super::http::{Endpoint, FailureKind, TIMEOUTS, Timeouts, request, send};
use super::Exit;
use super::common::encode_component;
use super::flow_text::{Lines, link_text};
use super::task::{WAIT_HEARTBEAT, backoff, rotated_before};
use crate::shared::protocol::routes;
use crate::shared::wire::{Decision, DecisionsReply};
use serde_json::{Value, json};
use std::thread;
use std::time::{Duration, Instant};

/// The longest duration the daemon's `duration()` accepts: 366 days.
const MAX_DURATION_SECS: u64 = 366 * 86_400;

/// Titles taken from the question's first line are cut here.
const TITLE_LIMIT: usize = 80;

#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
pub(crate) enum DecisionArgs {
    /// List open decisions you can see, newest first
    List {
        /// Also list answered, withdrawn and expired ones
        #[arg(long)]
        all: bool,
    },
    /// Show a decision: question, choices, links, deadline and answer
    Show { id: String },
    /// Answer a decision (requires the root token); the first answer wins
    #[command(
        after_help = "CHOICE is one of the decision's choice keys; an open question takes no CHOICE, only --comment.\nA choice that requires a comment is refused without --comment."
    )]
    Answer {
        id: String,
        /// The chosen choice's key
        choice: Option<String>,
        /// The answer's comment
        #[arg(long, value_name = "TEXT")]
        comment: Option<String>,
    },
    /// Ask the user a question in the Inbox and print its ID
    #[command(
        after_help = "Each --choice is KEY or KEY=LABEL. Without --choice the question is open: the user answers with a comment.\n--comment applies to every choice, or to the open question (default: none for choices, required for an open question).\nWith --deadline D (such as 24h), --default KEY is the answer when D passes.\nKeep the ID and run `slopctl decision wait ID`; do not poll decision show."
    )]
    Ask {
        /// The question, in Markdown; its first line is the title unless --title is given
        text: String,
        /// A choice the user can pick; repeatable
        #[arg(long = "choice", value_name = "KEY[=LABEL]")]
        choices: Vec<String>,
        /// Short title for the Inbox
        #[arg(long)]
        title: Option<String>,
        /// What the question is about: worktree:ID, card:KEY or task:ID; repeatable
        #[arg(long, value_name = "REF")]
        about: Vec<String>,
        /// Whether the answer takes a comment
        #[arg(long, value_parser = ["optional", "required"])]
        comment: Option<String>,
        /// Time the user has to answer before the default applies, such as 24h
        #[arg(long, value_name = "D", requires = "default")]
        deadline: Option<String>,
        /// The choice that answers the decision when the deadline passes
        #[arg(long, value_name = "KEY", requires = "deadline")]
        default: Option<String>,
        /// Project ID or name; an agent's own project by default
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        project: Option<String>,
    },
    /// Wait until a decision is answered and print the answer
    #[command(
        after_help = "Exits 0 when answered (also by its deadline's default), 1 when withdrawn, 2 when --timeout passes first.\nThe wait retries while the daemon is unreachable; progress and a heartbeat go to stderr. Do not poll decision show."
    )]
    Wait {
        id: String,
        /// Give up after this long, such as 30min or 2h
        #[arg(long, value_name = "D", value_parser = parse_duration)]
        timeout: Option<Duration>,
    },
    /// Withdraw a question you asked
    Withdraw { id: String },
}

pub(super) fn run(
    endpoint: &Endpoint,
    session: &str,
    json_output: bool,
    args: DecisionArgs,
) -> Result<(), Exit> {
    match args {
        DecisionArgs::List { all } => list(endpoint, session, json_output, all)?,
        DecisionArgs::Show { id } => {
            let value = request(endpoint, session, "GET", &decision_path(&id), None)?;
            emit(json_output, value, render_decision)?;
        }
        DecisionArgs::Answer {
            id,
            choice,
            comment,
        } => answer(endpoint, session, json_output, &id, choice, comment)?,
        DecisionArgs::Ask {
            text,
            choices,
            title,
            about,
            comment,
            deadline,
            default,
            project,
        } => {
            let body = ask_body(Ask {
                text,
                choices,
                title,
                about,
                comment,
                deadline,
                default,
                project,
            })?;
            let value = request(endpoint, session, "POST", routes::DECISIONS, Some(body))?;
            let decision: Decision = decode(value.clone())?;
            if json_output {
                print_json(&value);
            } else {
                let id = one_line(&decision.id);
                outln!("{id}");
                eprintln!("Wait for the answer with `slopctl decision wait {id}`.");
            }
        }
        DecisionArgs::Wait { id, timeout } => {
            let waited = wait_for_decision(endpoint, session, &id, TASK_WAIT_INTERVAL, timeout)?;
            return report_wait(json_output, &id, waited, timeout);
        }
        DecisionArgs::Withdraw { id } => {
            let value = request(endpoint, session, "DELETE", &decision_path(&id), None)?;
            if json_output {
                print_json(&value);
            } else {
                outln!("Withdrew decision {id}.");
            }
        }
    }
    Ok(())
}

fn decision_path(id: &str) -> String {
    routes::DECISION.replace(":id", &encode_component(id))
}

fn decode<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|error| format!("unexpected reply: {error}"))
}

fn emit(json_output: bool, value: Value, render: fn(&Decision) -> String) -> Result<(), String> {
    if json_output {
        print_json(&value);
    } else {
        outln!("{}", render(&decode(value)?));
    }
    Ok(())
}

fn list(endpoint: &Endpoint, session: &str, json_output: bool, all: bool) -> Result<(), String> {
    let reply: DecisionsReply =
        decode(request(endpoint, session, "GET", routes::DECISIONS, None)?)?;
    let mut decisions: Vec<Decision> = reply
        .decisions
        .into_iter()
        .filter(|decision| all || decision.state == "open")
        .collect();
    decisions.sort_by_key(|decision| std::cmp::Reverse(decision.created_ms));
    if json_output {
        print_json(&json!({"decisions": decisions}));
    } else if decisions.is_empty() {
        // An empty list prints nothing to stdout, like `task list`.
        eprintln!("no decisions");
    } else {
        let mut out = Lines::default();
        for decision in &decisions {
            out.line(list_line(decision));
        }
        outln!("{}", out.text());
    }
    Ok(())
}

/// `d-7  [open]  agent-x  Land feature x?  deadline in 3h`.
fn list_line(decision: &Decision) -> String {
    let mut line = format!(
        "{}  [{}]  {}  {}",
        decision.id, decision.state, decision.asker, decision.title
    );
    if decision.state == "open"
        && let Some(deadline) = decision.deadline_ms
    {
        line.push_str(&format!("  deadline {}", relative(deadline)));
    }
    if let Some(answer) = &decision.answer {
        line.push_str(&format!("  -> {}", answer_choice(answer)));
    }
    line.push_str(&format!("  {}", age(decision.created_ms)));
    one_line(&line)
}

fn answer_choice(answer: &crate::shared::wire::DecisionAnswer) -> String {
    if answer.choice.is_empty() {
        "answered".to_owned()
    } else {
        answer.choice.clone()
    }
}

fn render_decision(decision: &Decision) -> String {
    let mut out = Lines::default();
    let run = decision
        .run
        .as_ref()
        .map(|run| format!(", run {run}"))
        .unwrap_or_default();
    out.line(format!(
        "{}  [{}]  asked by {} in {}{run}, {}",
        decision.id,
        decision.state,
        decision.asker,
        decision.project,
        age(decision.created_ms)
    ));
    out.line(&decision.title);
    for line in decision.body.trim().lines() {
        out.line(format!("  {line}"));
    }
    if decision.choices.is_empty() {
        out.line(format!(
            "open question; comment {}",
            if decision.comment.is_empty() {
                "none"
            } else {
                &decision.comment
            }
        ));
    } else {
        out.line("choices");
        for choice in &decision.choices {
            let label = if choice.label.is_empty() || choice.label == choice.key {
                String::new()
            } else {
                format!("  {}", choice.label)
            };
            let comment = match choice.comment.as_str() {
                "optional" => "  (comment optional)",
                "required" => "  (comment required)",
                _ => "",
            };
            out.line(format!("  {}{label}{comment}", choice.key));
        }
    }
    if !decision.about.is_empty() {
        out.line(format!(
            "about     {}",
            decision
                .about
                .iter()
                .map(link_text)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if let Some(deadline) = decision.deadline_ms {
        out.line(format!(
            "deadline  {}{}",
            relative(deadline),
            decision
                .default_choice
                .as_ref()
                .map(|choice| format!(", then {choice}"))
                .unwrap_or_default()
        ));
    }
    if let Some(answer) = &decision.answer {
        out.line(answer_line(answer));
        for line in answer.comment.trim().lines() {
            out.line(format!("  {line}"));
        }
    }
    if !decision.earlier.is_empty() {
        out.line("earlier");
        for earlier in &decision.earlier {
            match &earlier.answer {
                Some(answer) => {
                    out.line(format!("  {}", answer_line(answer)));
                    for line in answer.comment.trim().lines() {
                        out.line(format!("    {line}"));
                    }
                }
                None => out.line(format!("  [{}] {}", earlier.state, earlier.title)),
            }
        }
    }
    if decision.state == "open" {
        let usage = if decision.choices.is_empty() {
            format!("slopctl decision answer {} --comment TEXT", decision.id)
        } else {
            format!(
                "slopctl decision answer {} CHOICE [--comment TEXT]",
                decision.id
            )
        };
        out.line(format!("answer    {usage}"));
    }
    out.text()
}

/// `answer    land by host 2m ago` or `by the deadline's default`.
fn answer_line(answer: &crate::shared::wire::DecisionAnswer) -> String {
    format!("answer    {}", answer_summary(answer))
}

/// `land by host 2m ago`: the answer without a label, as `wait` prints it. Choice keys may
/// hold spaces and even look like the label, so the label is never stripped back off.
fn answer_summary(answer: &crate::shared::wire::DecisionAnswer) -> String {
    let by = match answer.by.as_str() {
        "deadline" => "by the deadline's default".to_owned(),
        "" => String::new(),
        by => format!("by {by}"),
    };
    format!("{} {by} {}", answer_choice(answer), age(answer.at_ms))
}

/// Refuse locally what the decision already says the daemon would refuse: an unknown
/// choice, a choice on an open question, a missing required comment.
fn check_answer(
    decision: &Decision,
    choice: Option<&str>,
    comment: Option<&str>,
) -> Result<(), String> {
    let id = &decision.id;
    let rule = match (decision.choices.is_empty(), choice) {
        (true, Some(choice)) => {
            return Err(format!(
                "Decision {id} is an open question with no choices; answer with --comment TEXT instead of `{choice}`."
            ));
        }
        (true, None) => decision.comment.as_str(),
        (false, None) => {
            return Err(format!(
                "Decision {id} needs a CHOICE: {}.",
                choice_keys(decision)
            ));
        }
        (false, Some(choice)) => {
            let Some(known) = decision.choices.iter().find(|known| known.key == choice) else {
                return Err(format!(
                    "Decision {id} has no choice `{choice}`; choose one of {}.",
                    choice_keys(decision)
                ));
            };
            known.comment.as_str()
        }
    };
    if rule == "required" && comment.is_none_or(|comment| comment.trim().is_empty()) {
        return Err(match choice {
            Some(choice) => format!("Choice `{choice}` of decision {id} needs --comment TEXT."),
            None => format!("Decision {id} needs --comment TEXT."),
        });
    }
    Ok(())
}

fn choice_keys(decision: &Decision) -> String {
    decision
        .choices
        .iter()
        .map(|choice| choice.key.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn answer(
    endpoint: &Endpoint,
    session: &str,
    json_output: bool,
    id: &str,
    choice: Option<String>,
    comment: Option<String>,
) -> Result<(), String> {
    let path = decision_path(id);
    let decision: Decision = decode(request(endpoint, session, "GET", &path, None)?)?;
    check_answer(&decision, choice.as_deref(), comment.as_deref())?;
    let value = request(
        endpoint,
        session,
        "POST",
        &routes::DECISION_ANSWER.replace(":id", &encode_component(id)),
        Some(json!({
            "choice": choice.unwrap_or_default(),
            "comment": comment.unwrap_or_default(),
        })),
    )?;
    emit(json_output, value, render_decision)
}

/// The parsed `decision ask` arguments.
#[derive(Debug)]
struct Ask {
    text: String,
    choices: Vec<String>,
    title: Option<String>,
    about: Vec<String>,
    comment: Option<String>,
    deadline: Option<String>,
    default: Option<String>,
    project: Option<String>,
}

/// The `DecisionAsk` body. Choices are `KEY` or `KEY=LABEL`; `--comment` sets every choice's
/// rule, or the open question's, which needs a comment unless told otherwise.
fn ask_body(ask: Ask) -> Result<Value, String> {
    let text = ask.text.trim();
    if text.is_empty() {
        return Err("decision ask needs the question text.".into());
    }
    let title = match ask.title {
        Some(title) => title,
        None => {
            let first = text.lines().next().unwrap_or(text);
            let mut title: String = first.chars().take(TITLE_LIMIT).collect();
            if title.len() < first.len() {
                title.push('…');
            }
            title
        }
    };
    let mut choices: Vec<Value> = Vec::new();
    let mut keys: Vec<&str> = Vec::new();
    for choice in &ask.choices {
        let (key, label) = choice.split_once('=').unwrap_or((choice, choice));
        let key = key.trim();
        if key.is_empty() {
            return Err(format!(
                "--choice `{choice}` has no key; use KEY or KEY=LABEL."
            ));
        }
        if keys.contains(&key) {
            return Err(format!("--choice {key} is given twice."));
        }
        keys.push(key);
        choices.push(json!({
            "key": key,
            "label": label.trim(),
            "comment": ask.comment.as_deref().unwrap_or("none"),
        }));
    }
    if let Some(default) = &ask.default
        && !keys.contains(&default.as_str())
    {
        return Err(if keys.is_empty() {
            "--deadline and --default need choices; an open question has no default answer."
                .to_owned()
        } else {
            format!(
                "--default {default} is not one of the choices: {}.",
                keys.join(", ")
            )
        });
    }
    let comment = if choices.is_empty() {
        ask.comment.as_deref().unwrap_or("required")
    } else {
        "none"
    };
    Ok(json!({
        "project": ask.project.unwrap_or_default(),
        "title": title,
        "body": text,
        "choices": choices,
        "comment": comment,
        "deadline": ask.deadline,
        "default_choice": ask.default,
        "about": ask.about,
    }))
}

/// How a wait ended.
#[derive(Debug)]
pub(crate) enum Waited {
    /// Answered, withdrawn or expired.
    Closed(Value),
    /// Still open when `--timeout` passed; the last reply read.
    TimedOut(Option<Value>),
}

/// Poll the decision until it leaves `open`, like `task wait`: an endpoint that has
/// answered may go away and come back (outages back off and retry, a 401 re-reads the
/// rotated descriptor); one that never answered fails at once.
pub(crate) fn wait_for_decision(
    endpoint: &Endpoint,
    session: &str,
    id: &str,
    interval: Duration,
    timeout: Option<Duration>,
) -> Result<Waited, String> {
    wait_reporting(endpoint, session, id, interval, timeout, &mut |line| {
        eprintln!("{line}");
    })
}

/// [`wait_for_decision`], with progress lines handed to `report` (stderr in use). A state
/// is reported only after a reply carried it; outages report themselves, never `open`.
fn wait_reporting(
    endpoint: &Endpoint,
    session: &str,
    id: &str,
    interval: Duration,
    timeout: Option<Duration>,
    report: &mut dyn FnMut(String),
) -> Result<Waited, String> {
    let path = decision_path(id);
    let started = Instant::now();
    // Every step is bounded by the deadline: requests time out by then, credential
    // re-reads stop, and a reply that arrives after it counts as the timeout, not as the
    // answer, so `--timeout` means what it says.
    let deadline = timeout.and_then(|timeout| started.checked_add(timeout));
    let expired = || deadline.is_some_and(|deadline| Instant::now() >= deadline);
    let mut endpoint = endpoint.clone();
    let mut failures: u32 = 0;
    let mut contacted = false;
    let mut last = None;
    let mut reported_at: Option<Instant> = None;
    let mut reported: Option<String> = None;
    loop {
        if expired() {
            return Ok(Waited::TimedOut(last));
        }
        let reply = send(&endpoint, session, "GET", &path, None, within(deadline));
        if expired() {
            return Ok(Waited::TimedOut(last));
        }
        let pause = match reply {
            Ok(value) => {
                failures = 0;
                contacted = true;
                // An empty Decision decodes with an empty state; waiting on it would never end.
                let state = match value.get("state").and_then(Value::as_str) {
                    Some(state) if !state.trim().is_empty() => one_line(state),
                    _ => {
                        return Err(format!(
                            "unexpected reply for decision {id}: it has no state"
                        ));
                    }
                };
                // Unknown states from a newer daemon count as closed only when named so.
                if matches!(state.as_str(), "answered" | "withdrawn" | "expired") {
                    return Ok(Waited::Closed(value));
                }
                if reported.as_deref() != Some(state.as_str())
                    || reported_at.is_none_or(|at| at.elapsed() >= WAIT_HEARTBEAT)
                {
                    report(format!(
                        "Waiting for decision {id}: {state} ({} s elapsed). The wait is active. Do not poll decision show.",
                        started.elapsed().as_secs()
                    ));
                    reported_at = Some(Instant::now());
                    reported = Some(state);
                }
                last = Some(value);
                interval
            }
            Err(error) if error.kind == FailureKind::Unauthorized => {
                match rotated_before(&endpoint, &error.message, interval, deadline) {
                    Ok(reloaded) => endpoint = reloaded,
                    Err(_refusal) if expired() => return Ok(Waited::TimedOut(last)),
                    Err(refusal) => return Err(refusal),
                }
                continue;
            }
            Err(error) if error.kind == FailureKind::Unavailable => {
                contacted |= error.answered;
                if !contacted {
                    return Err(error.message);
                }
                failures = failures.saturating_add(1);
                report(format!(
                    "Waiting for decision {id}: daemon unreachable ({}). Still waiting; decisions survive daemon restarts.",
                    one_line(&error.message)
                ));
                if let Some(Ok(reloaded)) = endpoint.reload()
                    && (reloaded.url != endpoint.url || reloaded.token != endpoint.token)
                {
                    endpoint = reloaded;
                    continue;
                }
                backoff(interval, failures)
            }
            Err(error) => return Err(error.message),
        };
        let pause = match deadline {
            Some(deadline) => pause.min(deadline.saturating_duration_since(Instant::now())),
            None => pause,
        };
        thread::sleep(pause);
    }
}

/// Request timeouts no longer than the time left before `deadline`.
fn within(deadline: Option<Instant>) -> Timeouts {
    let Some(deadline) = deadline else {
        return TIMEOUTS;
    };
    // Never zero: a zero timeout may mean none. The caller rechecks the deadline after.
    let left = deadline
        .saturating_duration_since(Instant::now())
        .max(Duration::from_millis(1));
    Timeouts {
        connect: TIMEOUTS.connect.min(left),
        read: TIMEOUTS.read.min(left),
        write: TIMEOUTS.write.min(left),
    }
}

/// Print the outcome and turn it into the exit status: 0 answered or expired with the
/// default, 1 withdrawn, 2 timed out.
fn report_wait(
    json_output: bool,
    id: &str,
    waited: Waited,
    timeout: Option<Duration>,
) -> Result<(), Exit> {
    let value = match waited {
        Waited::Closed(value) => value,
        Waited::TimedOut(last) => {
            if json_output && let Some(last) = &last {
                print_json(last);
            }
            return Err(Exit {
                status: 2,
                message: timed_out(id, last.as_ref(), timeout),
            });
        }
    };
    let decision: Decision = decode(value.clone())?;
    if json_output {
        print_json(&value);
    } else {
        outln!("{}", answer_text(&decision));
    }
    if decision.state == "withdrawn" {
        return Err(Exit {
            status: 1,
            message: format!("decision {id} was withdrawn"),
        });
    }
    Ok(())
}

/// The timeout's message. The wait ended without a fresh reading, so the state is never
/// claimed as current: only the last one observed, if any reply came at all.
fn timed_out(id: &str, last: Option<&Value>, timeout: Option<Duration>) -> String {
    let after = timeout
        .map(|timeout| format!(" after {timeout:?}"))
        .unwrap_or_default();
    let state = match last
        .and_then(|value| value.get("state"))
        .and_then(Value::as_str)
    {
        Some(state) => format!(
            "its last observed state was {} and may have changed since",
            one_line(state)
        ),
        None => "its state was not read before the timeout".to_owned(),
    };
    format!(
        "waiting for decision {id} timed out{after}; {state}. Wait again with `slopctl decision wait {id}`."
    )
}

/// What `wait` prints: the answer and its comment, or the state it ended in.
fn answer_text(decision: &Decision) -> String {
    let mut out = Lines::default();
    match &decision.answer {
        Some(answer) => {
            out.line(answer_summary(answer));
            for line in answer.comment.trim().lines() {
                out.line(format!("  {line}"));
            }
        }
        None => out.line(&decision.state),
    }
    out.text()
}

/// A duration such as `90s`, `30min`, `2h` or `1h 30m`, in the units the daemon's
/// `duration()` takes (`s`/`sec`, `m`/`min`, `h`, `d`).
pub(crate) fn parse_duration(text: &str) -> Result<Duration, String> {
    let usage = || format!("`{text}` is not a duration; use s, min, h or d, such as 30min or 2h.");
    let mut rest = text.trim();
    let mut seconds: u64 = 0;
    if rest.is_empty() {
        return Err(usage());
    }
    while !rest.is_empty() {
        let digits = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        let (number, tail) = rest.split_at(digits);
        let number = number.parse::<u64>().map_err(|_error| usage())?;
        let tail = tail.trim_start();
        let letters = tail
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(tail.len());
        let (unit, tail) = tail.split_at(letters);
        let scale = match unit {
            "s" | "sec" => 1,
            "m" | "min" => 60,
            "h" => 3600,
            "d" => 86400,
            _ => return Err(usage()),
        };
        seconds = number
            .checked_mul(scale)
            .and_then(|n| seconds.checked_add(n))
            .ok_or_else(usage)?;
        rest = tail.trim_start();
    }
    // The daemon's own limit (`timer_trigger::duration`); it also keeps the deadline
    // representable, so a timeout never silently becomes an endless wait.
    if !(1..=MAX_DURATION_SECS).contains(&seconds) {
        return Err(format!(
            "`{text}` is outside 1s to 366d; use a duration in that range."
        ));
    }
    Ok(Duration::from_secs(seconds))
}

#[cfg(test)]
#[path = "decision_tests.rs"]
mod tests;
