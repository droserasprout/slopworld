//! Decision requests: list, show, answer, ask, wait and withdraw. Decisions are questions to
//! the user in the Inbox; the daemon owns who may ask, see and answer them, deadlines and
//! the first-answer-wins rule. This module owns the argument schema, the local refusals the
//! CLI can make from what it already read (a missing required comment or item text, an
//! unknown choice or item), and `wait`, which polls like `task wait` and reports the
//! outcome as an exit status.

use super::super::TASK_WAIT_INTERVAL;
use super::super::format::{age, one_line, print_json, relative};
use super::super::http::{Endpoint, FailureKind, TIMEOUTS, Timeouts, request, send};
use super::Exit;
use super::common::encode_component;
use super::flow_text::{Lines, link_text};
use super::task::{WAIT_HEARTBEAT, backoff, rotated_before};
use crate::shared::protocol::routes;
use crate::shared::wire::{Decision, DecisionAnswer, DecisionItemAnswer, DecisionsReply};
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
    Show {
        /// Decision ID
        id: String,
    },
    /// Answer a decision (the user only: requires the root token); the first answer wins
    #[command(
        after_help = "CHOICE is one of the decision's choice keys; an open question takes no CHOICE, only --comment.\nA choice that requires a comment is refused without --comment.\nItems you do not name keep their defaults; a ticked item that requires text is refused without --item-text."
    )]
    Answer {
        /// Decision ID
        id: String,
        /// The chosen choice's key
        choice: Option<String>,
        /// The answer's comment
        #[arg(long, value_name = "TEXT")]
        comment: Option<String>,
        /// Tick an item; repeatable
        #[arg(long = "check", value_name = "KEY")]
        check: Vec<String>,
        /// Clear an item; repeatable
        #[arg(long = "uncheck", value_name = "KEY")]
        uncheck: Vec<String>,
        /// Write a line of text on an item; repeatable
        #[arg(long = "item-text", value_name = "KEY=TEXT")]
        item_text: Vec<String>,
    },
    /// Ask the user a question in the Inbox and print its ID
    #[command(
        after_help = "Each --choice is KEY or KEY=LABEL. Without --choice the question is open: the user answers with a comment.\n--comment applies to every choice, or to the open question (default: none for choices, required for an open question).\nEach --item is a row the user ticks or clears and may write a line on; it starts ticked.\nWith --deadline D (such as 24h), --default KEY is the answer when D passes.\nKeep the ID and run `slopctl decision wait ID`; do not poll decision show."
    )]
    Ask {
        /// The question, in Markdown; its first line is the title unless --title is given
        text: String,
        /// A choice the user can pick; repeatable
        #[arg(long = "choice", value_name = "KEY[=LABEL]")]
        choices: Vec<String>,
        /// A row with a checkbox and a text field, answered with the choice; repeatable
        #[arg(long = "item", value_name = "KEY=LABEL[::DESCRIPTION]")]
        items: Vec<String>,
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
        after_help = "Exits 0 when answered (also by its deadline's default), 1 when withdrawn, 2 when --timeout passes first.\nThe wait retries while the daemon is unreachable; state changes go to stderr. Do not poll decision show."
    )]
    Wait {
        /// Decision ID
        id: String,
        /// Give up after this long, such as 30min or 2h
        #[arg(long, value_name = "D", value_parser = parse_duration)]
        timeout: Option<Duration>,
    },
    /// Withdraw a question you asked
    Withdraw {
        /// Decision ID
        id: String,
    },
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
            check,
            uncheck,
            item_text,
        } => {
            let items = ItemFlags {
                check,
                uncheck,
                text: item_text,
            };
            answer(endpoint, session, json_output, &id, choice, comment, &items)?;
        }
        DecisionArgs::Ask {
            text,
            choices,
            items,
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
                items,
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
    if decision.answer.is_none() {
        asked_items(&mut out, decision);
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
        answered_items(&mut out, decision, answer, "  ");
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
                    answered_items(&mut out, earlier, answer, "    ");
                }
                None => out.line(format!("  [{}] {}", earlier.state, earlier.title)),
            }
        }
    }
    if decision.state == "open" {
        out.line(format!("answer    {}", answer_usage(decision)));
    }
    out.text()
}

/// How to answer an open decision.
fn answer_usage(decision: &Decision) -> String {
    let mut usage = if decision.choices.is_empty() {
        format!("slopctl decision answer {} --comment TEXT", decision.id)
    } else {
        format!(
            "slopctl decision answer {} CHOICE [--comment TEXT]",
            decision.id
        )
    };
    if !decision.items.is_empty() {
        usage.push_str(" [--check KEY] [--uncheck KEY] [--item-text KEY=TEXT]");
    }
    usage
}

/// The asked items with their default ticks, input rules and descriptions.
fn asked_items(out: &mut Lines, decision: &Decision) {
    if decision.items.is_empty() {
        return;
    }
    out.line("items");
    for item in &decision.items {
        let label = if item.label.is_empty() || item.label == item.key {
            String::new()
        } else {
            format!("  {}", item.label)
        };
        let input = match item.input.as_str() {
            "optional" => "  (text optional)",
            "required" => "  (text required when ticked)",
            _ => "",
        };
        out.line(format!(
            "  {} {}{label}{input}",
            tick(item.checked),
            item.key
        ));
        for line in item.description.trim().lines() {
            out.line(format!("      {line}"));
        }
    }
}

fn tick(checked: bool) -> &'static str {
    if checked { "[x]" } else { "[ ]" }
}

/// Each answered item: its tick, key and label, then its text indented under it.
fn answered_items(out: &mut Lines, decision: &Decision, answer: &DecisionAnswer, indent: &str) {
    for item in &answer.items {
        let label = decision
            .items
            .iter()
            .find(|asked| asked.key == item.key)
            .map(|asked| asked.label.as_str())
            .filter(|label| !label.is_empty() && *label != item.key)
            .map(|label| format!("  {label}"))
            .unwrap_or_default();
        out.line(format!(
            "{indent}{} {}{label}",
            tick(item.checked),
            item.key
        ));
        for line in item.text.trim().lines() {
            out.line(format!("{indent}    {line}"));
        }
    }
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

/// `answer`'s item flags as given.
#[derive(Debug, Default)]
struct ItemFlags {
    check: Vec<String>,
    uncheck: Vec<String>,
    /// `KEY=TEXT`.
    text: Vec<String>,
}

/// The rows the flags change, in the decision's order, checked locally as the daemon would:
/// unknown keys, a key both ticked and cleared, text on a row that takes none, and a ticked
/// row that requires text without it. Rows the flags leave alone are not sent.
fn item_answers(decision: &Decision, flags: &ItemFlags) -> Result<Vec<DecisionItemAnswer>, String> {
    let id = &decision.id;
    let mut texts: Vec<(&str, &str)> = Vec::new();
    for given in &flags.text {
        let Some((key, text)) = given.split_once('=') else {
            return Err(format!("--item-text `{given}` has no `=`; use KEY=TEXT."));
        };
        let key = key.trim();
        if texts.iter().any(|(known, _)| *known == key) {
            return Err(format!("--item-text {key} is given twice."));
        }
        texts.push((key, text.trim()));
    }
    let named = flags
        .check
        .iter()
        .chain(&flags.uncheck)
        .map(|key| key.trim())
        .chain(texts.iter().map(|(key, _)| *key));
    for key in named {
        if !decision.items.iter().any(|item| item.key == key) {
            return Err(if decision.items.is_empty() {
                format!("Decision {id} has no items; `{key}` is not one.")
            } else {
                format!(
                    "Decision {id} has no item `{key}`; its items are {}.",
                    decision
                        .items
                        .iter()
                        .map(|item| item.key.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            });
        }
    }
    let mut rows = Vec::new();
    for item in &decision.items {
        let ticked = flags.check.iter().any(|key| key.trim() == item.key);
        let cleared = flags.uncheck.iter().any(|key| key.trim() == item.key);
        let text = texts
            .iter()
            .find(|(key, _)| *key == item.key)
            .map(|(_, text)| *text);
        if ticked && cleared {
            return Err(format!(
                "Item `{}` is given both --check and --uncheck.",
                item.key
            ));
        }
        let checked = if ticked || cleared {
            ticked
        } else {
            item.checked
        };
        let text = text.unwrap_or_default();
        if item.input == "none" && !text.is_empty() {
            return Err(format!(
                "Item `{}` of decision {id} takes no text.",
                item.key
            ));
        }
        if item.input == "required" && checked && text.is_empty() {
            return Err(format!(
                "Item `{}` of decision {id} is ticked and needs --item-text {}=TEXT.",
                item.key, item.key
            ));
        }
        if ticked || cleared || !text.is_empty() {
            rows.push(DecisionItemAnswer {
                key: item.key.clone(),
                checked,
                text: text.to_owned(),
            });
        }
    }
    Ok(rows)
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
    flags: &ItemFlags,
) -> Result<(), String> {
    let path = decision_path(id);
    let decision: Decision = decode(request(endpoint, session, "GET", &path, None)?)?;
    check_answer(&decision, choice.as_deref(), comment.as_deref())?;
    let items = item_answers(&decision, flags)?;
    let value = request(
        endpoint,
        session,
        "POST",
        &routes::DECISION_ANSWER.replace(":id", &encode_component(id)),
        Some(json!({
            "choice": choice.unwrap_or_default(),
            "comment": comment.unwrap_or_default(),
            "items": items,
        })),
    )?;
    emit(json_output, value, render_decision)
}

/// The parsed `decision ask` arguments.
#[derive(Debug)]
struct Ask {
    text: String,
    choices: Vec<String>,
    items: Vec<String>,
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
    let items = ask_items(&ask.items)?;
    Ok(json!({
        "project": ask.project.unwrap_or_default(),
        "title": title,
        "body": text,
        "choices": choices,
        "comment": comment,
        "deadline": ask.deadline,
        "default_choice": ask.default,
        "about": ask.about,
        "items": items,
    }))
}

/// `--item KEY=LABEL[::DESCRIPTION]` rows: ticked, with optional text.
fn ask_items(given: &[String]) -> Result<Vec<Value>, String> {
    let mut keys: Vec<&str> = Vec::new();
    let mut items = Vec::with_capacity(given.len());
    for item in given {
        let (key, rest) = item.split_once('=').unwrap_or((item, ""));
        let (label, description) = rest.split_once("::").unwrap_or((rest, ""));
        let key = key.trim();
        if key.is_empty() {
            return Err(format!(
                "--item `{item}` has no key; use KEY=LABEL[::DESCRIPTION]."
            ));
        }
        if keys.contains(&key) {
            return Err(format!("--item {key} is given twice."));
        }
        keys.push(key);
        let label = label.trim();
        items.push(json!({
            "key": key,
            "label": if label.is_empty() { key } else { label },
            "description": description.trim(),
            "checked": true,
            "input": "optional",
        }));
    }
    Ok(items)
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

/// What a wait prints as the state while the daemon does not answer.
const UNREACHABLE: &str = "daemon unreachable";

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
    // The state last printed and when; an outage is one too, so its end is news.
    let mut reported: Option<(String, Instant)> = None;
    let is_news = |reported: &Option<(String, Instant)>, state: &str| {
        reported
            .as_ref()
            .is_none_or(|(last, at)| last != state || at.elapsed() >= WAIT_HEARTBEAT)
    };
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
                if is_news(&reported, &state) {
                    report(format!(
                        "Waiting for decision {id}: {state} ({} s elapsed). The wait is active. Do not poll decision show.",
                        started.elapsed().as_secs()
                    ));
                    reported = Some((state, Instant::now()));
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
                if is_news(&reported, UNREACHABLE) {
                    report(format!(
                        "Waiting for decision {id}: {UNREACHABLE} ({}). Still waiting; decisions survive daemon restarts.",
                        one_line(&error.message)
                    ));
                    reported = Some((UNREACHABLE.to_owned(), Instant::now()));
                }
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
            answered_items(&mut out, decision, answer, "");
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
