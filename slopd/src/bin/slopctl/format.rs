use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) fn emit(v: &Value, json: bool) {
    if json {
        print_json(v);
    } else {
        print_value(v);
    }
}

pub(crate) fn print_json(v: &Value) {
    let json = serde_json::to_string_pretty(v).unwrap_or_default();
    crate::stdout::write_raw(&json_safe(&json), true);
}

pub(crate) fn print_value(v: &Value) {
    if let Some(tasks) = v.get("tasks").and_then(Value::as_array) {
        for t in tasks {
            print_task(t);
        }
    } else if let Some(task) = v.get("task") {
        print_task(task);
    } else {
        print_json(v);
    }
}

/// A task the caller has just created: its status line, its worker and how to wait for it,
/// without the text the caller wrote.
pub(crate) fn emit_created(v: &Value, json: bool) {
    let Some(task) = v.get("task").filter(|_| !json) else {
        return emit(v, json);
    };
    outln!("{}", task_header(task));
    print_warnings(task);
    if let Some(worker) = v.get("worker") {
        let name = worker["name"]
            .as_str()
            .or_else(|| worker["session"].as_str())
            .unwrap_or("?");
        outln!("worker   {name}");
    }
    if let Some(id) = task["id"].as_str() {
        outln!("next     slopctl task wait {id}");
    }
}

/// A task's first line: ID, sender, recipient, status and age.
pub(crate) fn task_header(t: &Value) -> String {
    let created = t["created_ms"].as_u64().unwrap_or(0);
    let updated = t["updated_ms"].as_u64().unwrap_or(created);
    let mut when = age(created);
    if updated > created {
        when.push_str(&format!(", moved {}", age(updated)));
    }
    format!(
        "{}  {} -> {}  [{}]  {}",
        t["id"].as_str().unwrap_or("?"),
        t["from"].as_str().unwrap_or("?"),
        t["to"].as_str().unwrap_or("?"),
        t["status"].as_str().unwrap_or("?"),
        when
    )
}

pub(crate) fn print_task(t: &Value) {
    outln!("{}", task_header(t));
    print_task_text(t["body"].as_str().unwrap_or(""));
    if let Some(history) = t["history"]
        .as_array()
        .filter(|history| !history.is_empty())
    {
        for update in history {
            outln!(
                "  {} [{}] at {}",
                update["sender"].as_str().unwrap_or("?"),
                update["status"].as_str().unwrap_or("?"),
                update["timestamp_ms"].as_u64().unwrap_or(0)
            );
            if let Some(note) = update["note"].as_str() {
                print_task_text(note);
            }
        }
    } else if let Some(note) = t["note"].as_str() {
        print_task_text(note);
    }
    print_result(t);
    print_warnings(t);
    if let Some(worker) = t.get("worker") {
        outln!(
            "  worker {} under {}{}",
            worker["session"].as_str().unwrap_or("?"),
            worker["parent"].as_str().unwrap_or("?"),
            if worker["durable"].as_bool().unwrap_or(false) {
                " (durable)"
            } else {
                " (one-shot)"
            }
        );
    }
}

/// How a task ended, for its sender: the status line and the whole result, without the
/// sender's own text and the updates on the way.
pub(crate) fn print_outcome(t: &Value) {
    outln!("{}", task_header(t));
    let note = t["note"].as_str();
    if let Some(note) = note {
        print_task_text(note);
    }
    // A cancellation keeps the last report as the note; its reason is only in the history.
    let closing = t["history"]
        .as_array()
        .and_then(|history| history.last())
        .and_then(|update| update["note"].as_str());
    if let Some(closing) = closing.filter(|closing| note != Some(closing)) {
        print_task_text(closing);
    }
    print_result(t);
    print_warnings(t);
}

fn print_warnings(t: &Value) {
    if let Some(ahead) = t["worker_slot_ahead"].as_u64() {
        outln!("  waiting for a worker slot ({ahead} ahead)");
    }
    // A follow-up, which the warning suggests, cannot pass a dialog.
    if let Some(warning) = t["worker_warning"].as_str()
        && t["recipient_held"].is_null()
    {
        outln!("  {warning}");
    }
    if let Some(held) = t["recipient_held"].as_str() {
        outln!("  held: {held}; follow-ups fail until someone answers it in that terminal");
    }
}

/// The declared result fields and, once finished, their values.
fn print_result(t: &Value) {
    let Some(declared) = t["result"].as_array().filter(|fields| !fields.is_empty()) else {
        return;
    };
    let values: Option<Value> = t["fields_json"]
        .as_str()
        .and_then(|text| serde_json::from_str(text).ok());
    outln!("  result");
    for field in declared {
        let name = field["name"].as_str().unwrap_or("?");
        let kind = match field["kind"].as_str().unwrap_or("?") {
            "choice" => field["choices"]
                .as_array()
                .map(|choices| {
                    choices
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("|")
                })
                .unwrap_or_default(),
            kind => kind.to_owned(),
        };
        match values.as_ref().and_then(|values| values.get(name)) {
            Some(Value::String(value)) => {
                outln!("    {name} ({kind}) = {}", value.replace('\n', "\n      "))
            }
            Some(value) => outln!("    {name} ({kind}) = {value}"),
            None => outln!("    {name} ({kind})"),
        }
    }
}

/// Frame continuation and empty lines so task text cannot resemble a new record.
fn print_task_text(text: &str) {
    outln!("  {}", text.replace('\n', "\n  "));
}

pub(crate) fn print_status(v: &Value) {
    outln!("session   {}", v["session"].as_str().unwrap_or("?"));
    outln!("endpoint  {}", v["endpoint"].as_str().unwrap_or("?"));
    if v["daemon"] != json!("ok") {
        outln!(
            "daemon    unreachable: {}",
            v["error"].as_str().unwrap_or("?")
        );
        return;
    }
    outln!(
        "daemon    ok, slopd {}",
        v["version"].as_str().unwrap_or("?")
    );
    match (v["waiting"].as_u64(), v["sent"].as_u64()) {
        (Some(waiting), Some(sent)) => outln!("pending   {waiting} for you, {sent} you sent"),
        _ => outln!("pending   unknown: {}", v["error"].as_str().unwrap_or("?")),
    }
}

/// Format the elapsed time since a timestamp for the inbox.
/// Use the largest whole unit available: days, hours, minutes, or seconds.
pub(crate) fn age(ms: u64) -> String {
    age_at(ms, now_ms())
}

/// Text from other parties (agents, flows, card authors) made safe to print: control
/// characters and bidirectional overrides, which could erase or reorder what the terminal
/// shows, are written as escapes such as `\u{1b}`. Line breaks and tabs stay. JSON output
/// has its own escapes, see [`json_safe`].
pub(crate) fn terminal_safe(text: &str) -> String {
    escape(&text.replace("\r\n", "\n"), |c| c == '\n' || c == '\t')
}

/// Program output for the terminal: without its colors and cursor moves, the rest escaped.
/// Line by line, because an unterminated sequence swallows the rest of what is stripped.
pub(crate) fn plain(text: &str) -> String {
    let lines: Vec<String> = text
        .split('\n')
        .map(|line| {
            let line = line.strip_suffix('\r').unwrap_or(line);
            terminal_safe(&anstream::adapter::strip_str(line).to_string())
        })
        .collect();
    lines.join("\n")
}

/// Encoded JSON with the characters serde leaves raw (DEL, C1 and bidirectional marks) as
/// `\uXXXX`. They occur only inside strings, and all fit one such escape.
pub(crate) fn json_safe(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    for c in json.chars() {
        if c != '\n' && hostile(c) {
            out.push_str(&format!("\\u{:04x}", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

/// [`terminal_safe`] for a field shown on one line: line breaks are escaped too, so a
/// title cannot start a line that looks like the output's own.
pub(crate) fn one_line(text: &str) -> String {
    escape(text, |c| c == '\t')
}

fn escape(text: &str, keep: impl Fn(char) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if keep(c) || !hostile(c) {
            out.push(c);
        } else {
            out.extend(c.escape_default());
        }
    }
    out
}

/// Controls (C0, DEL, C1) and the invisible marks that reorder text.
fn hostile(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
}

/// A past time as an age, a future one (a deadline) as `in 3h`.
pub(crate) fn relative(ms: u64) -> String {
    relative_at(ms, now_ms())
}

fn now_ms() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
    )
    .unwrap_or(u64::MAX)
}

fn relative_at(ms: u64, now: u64) -> String {
    if ms <= now {
        return age_at(ms, now);
    }
    let secs = (ms - now) / 1000;
    match secs {
        0..=59 => format!("in {secs}s"),
        60..=3599 => format!("in {}m", secs / 60),
        3600..=86399 => format!("in {}h", secs / 3600),
        _ => format!("in {}d", secs / 86400),
    }
}

fn age_at(ms: u64, now: u64) -> String {
    let secs = now.saturating_sub(ms) / 1000;
    match secs {
        0..=59 => format!("{secs}s ago"),
        60..=3599 => format!("{}m ago", secs / 60),
        3600..=86399 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86400),
    }
}

#[cfg(test)]
#[path = "format_tests.rs"]
mod tests;
