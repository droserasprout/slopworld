//! The agent briefing: who the caller is, its current task and cards, and how work is
//! done in SlopWorld. App presets run it as a session-start hook, which both Claude Code
//! and Codex repeat after compaction, so the briefing survives long sessions. Hooks
//! add plain stdout to the agent's context; every section degrades to one line and the
//! command never fails, because a failed hook would only leave the agent unbriefed.
//!
//! The daemon decides which rules the caller gets (`application/briefing.rs`); this module
//! lays them out with what it reads itself, within [`BRIEFING_LIMIT`].

use super::super::format::{one_line, print_json, terminal_safe};
use super::super::http::{Endpoint, request};
use super::board::fetch;
use super::common::encode_component;
use super::flow::{list_flows, valid_name};
use super::task::open_received;
use crate::shared::briefing;
use crate::shared::protocol::{enums::task_status, routes};
use crate::shared::wire::{BoardCatalog, BriefingReply, FlowSummary};
use serde_json::{Value, json};
use std::fmt::Write;

/// Claude Code replaces hook output over 10,000 characters with a file path and a short
/// preview (code.claude.com/docs/en/hooks), so the briefing stays below that. Counted in
/// UTF-16 units, the larger count wherever the two differ.
const BRIEFING_LIMIT: usize = 9500;

/// Longer task bodies end with a pointer to `task show`; the briefing stays small. Measured
/// as printed ([`fitting`]).
const TASK_BODY_LIMIT: usize = 800;
/// More cards than this end with a count and a pointer to `board show --assignee me`,
/// which lists every card assigned to the caller, Done included.
const CARD_LIMIT: usize = 8;

/// Card titles are cut here.
const TITLE_LIMIT: usize = 120;

/// The fixed start of the rules; the daemon's rules follow as `### Title` sections.
const RULES: &str = "\
## How work is done in SlopWorld
Your task comes first, then the project's own instructions, then these rules.

### Tasks
Start an assigned task with `slopctl task accept`: it prints the task and how to report on \
it. Report with `slopctl task progress`; end with `slopctl task finish` or `slopctl task \
fail`. With several tasks open, pass `--id ID`.
";

const CLOSING: &str = "
Details: `slopctl COMMAND --help`. Run `slopctl prime` again to refresh this briefing.
";

const START_TASK: &str = "Start with `slopctl task accept`; it prints the whole task.\n";

/// More flows than this end with a count and a pointer to `flow list`.
const FLOW_LIMIT: usize = 12;
/// The whole flows section's budget in bytes; flows past it are counted, not shown.
const FLOW_SECTION_LIMIT: usize = 1200;
/// Per-field budgets in characters for flow text in the briefing.
const FIELD_LIMIT: usize = 200;
const NAME_LIMIT: usize = 40;

/// More open tasks than this end with a count and a pointer to `task list --received`.
const TASK_LIMIT: usize = 8;
/// One-line summaries of open tasks are cut here, measured as printed ([`fitting`]).
const SUMMARY_LIMIT: usize = 120;

/// What the briefing knows; a section that could not be read carries its error.
#[derive(Debug)]
struct Briefing<'a> {
    session: &'a str,
    project: Option<&'a str>,
    tasks: Tasks,
    cards: Result<Vec<CardLine>, String>,
    /// The caller's board's columns by role, when the board could be read.
    roles: Option<BoardRoles>,
    /// The rules the daemon chose for the caller, and its project's text.
    rules: Result<BriefingReply, String>,
    /// Flows of the caller's project; empty when there are none or they could not be read,
    /// since the section only informs and agents without the flows permission see none.
    flows: Vec<FlowSummary>,
}

/// The names of the caller's board columns that the rules refer to by role. An untyped
/// board has none, and the rules get a generic wording.
#[derive(Debug, Default, PartialEq, Eq)]
struct BoardRoles {
    typed: bool,
    /// The caller may set column roles.
    admin: bool,
    in_progress: Option<String>,
    blocked: Option<String>,
}

impl BoardRoles {
    /// The project's board: the active board named as the project, else the only one.
    fn of(catalog: &BoardCatalog, project: Option<&str>) -> Option<Self> {
        let active: Vec<_> = catalog.boards.iter().filter(|b| !b.archived).collect();
        let board = project
            .and_then(|name| active.iter().find(|b| b.name == name))
            .or(match active.as_slice() {
                [board] => Some(board),
                _ => None,
            })?;
        let named = |role: &str| {
            board
                .columns
                .iter()
                .find(|column| column.role == role)
                .map(|column| column.name.clone())
        };
        Some(Self {
            typed: board.columns.iter().any(|column| !column.role.is_empty()),
            admin: catalog.can_admin,
            in_progress: named("in_progress"),
            blocked: named("blocked"),
        })
    }
}

/// `text` with `{{ in_progress }}` and `{{ blocked }}` replaced by the board's column names,
/// or by a generic wording without one. Other placeholders stay as written.
fn fill_columns(text: &str, roles: Option<&BoardRoles>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("{{") {
        out.push_str(before);
        let Some((name, following)) = after.split_once("}}") else {
            out.push_str("{{");
            rest = after;
            continue;
        };
        let (column, generic) = match name.trim() {
            "in_progress" => (
                roles.and_then(|roles| roles.in_progress.as_deref()),
                "the board's in-progress column",
            ),
            "blocked" => (
                roles.and_then(|roles| roles.blocked.as_deref()),
                "the board's blocked column",
            ),
            // Only the braces: the text after them may hold a known placeholder.
            _ => {
                out.push_str("{{");
                rest = after;
                continue;
            }
        };
        match column {
            Some(column) => out.push_str(&format!("*{}*", one_line(column))),
            None => out.push_str(generic),
        }
        rest = following;
    }
    out.push_str(rest);
    out
}

/// The caller's tasks. A durable agent can receive tasks after launch, so open received
/// tasks come first and the launch task (SLOPWORLD_TASK_ID) only when none is open.
#[derive(Debug)]
enum Tasks {
    None,
    One(String, Result<Value, String>),
    /// Several open tasks; id-less task commands refuse to choose between them.
    Several(Vec<Value>),
    Unreadable(String),
}

impl Tasks {
    fn ids(&self) -> Vec<&str> {
        match self {
            Self::One(id, _) => vec![id.as_str()],
            Self::Several(tasks) => tasks.iter().filter_map(|t| t["id"].as_str()).collect(),
            Self::None | Self::Unreadable(_) => Vec::new(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct CardLine {
    key: String,
    column: String,
    title: String,
    worktrees: Vec<String>,
}

pub(super) fn run_prime(
    endpoint: &Endpoint,
    session: &str,
    json_output: bool,
    task: Option<&str>,
) -> Result<(), String> {
    let project = std::env::var("SLOPWORLD_PROJECT")
        .ok()
        .filter(|value| !value.trim().is_empty());
    let tasks = match open_received(endpoint, session) {
        Err(error) => Tasks::Unreadable(error),
        Ok(open) if open.len() > 1 => Tasks::Several(open),
        Ok(mut open) => match (open.pop(), task) {
            (Some(open), _) => {
                let id = open.get("id").and_then(Value::as_str).unwrap_or("?");
                Tasks::One(id.to_owned(), Ok(open))
            }
            (None, Some(id)) => {
                let path = routes::TASK.replace(":id", &encode_component(id));
                let reply = request(endpoint, session, "GET", &path, None).and_then(|v| {
                    v.get("task")
                        .cloned()
                        .ok_or_else(|| "response is missing task".to_string())
                });
                Tasks::One(id.to_owned(), reply)
            }
            (None, None) => Tasks::None,
        },
    };
    let catalog = fetch(endpoint, session, &super::board::Fetch::summaries());
    let roles = catalog
        .as_ref()
        .ok()
        .and_then(|catalog| BoardRoles::of(catalog, project.as_deref()));
    let rules = read_rules(endpoint, session, catalog.as_ref().ok());
    let cards = catalog.map(|catalog| open_cards(&catalog, session, &tasks.ids()));
    let flows = project_flows(endpoint, session, project.as_deref());
    let text = compose(&Briefing {
        session,
        project: project.as_deref(),
        tasks,
        cards,
        roles,
        rules,
        flows,
    });
    if json_output {
        print_json(&json!({ "briefing": text }));
    } else {
        out!("{text}");
    }
    Ok(())
}

/// The caller's rules, without the Board rule when `catalog` has no active board: a grant
/// can outlive its board, which only the catalog tells. An unread catalog (`None`) keeps it.
fn read_rules(
    endpoint: &Endpoint,
    session: &str,
    catalog: Option<&BoardCatalog>,
) -> Result<BriefingReply, String> {
    let reply = request(endpoint, session, "GET", routes::BRIEFING, None)?;
    let mut rules: BriefingReply =
        serde_json::from_value(reply).map_err(|error| error.to_string())?;
    if catalog.is_some_and(|catalog| catalog.boards.iter().all(|board| board.archived)) {
        rules.rules.retain(|rule| rule.id != briefing::BOARD.id);
    }
    Ok(rules)
}

/// The project's flows, for agents in a project; none on any failure.
fn project_flows(endpoint: &Endpoint, session: &str, project: Option<&str>) -> Vec<FlowSummary> {
    match project {
        Some(project) => list_flows(endpoint, session, Some(project)).unwrap_or_default(),
        None => Vec::new(),
    }
}

/// Cards on active boards linked to the shown tasks, then the caller's other cards
/// outside the done-role column, in board order. Nothing guesses a role from a column's
/// name: on an untyped board every card is open.
fn open_cards(catalog: &BoardCatalog, session: &str, tasks: &[&str]) -> Vec<CardLine> {
    let mut linked = Vec::new();
    let mut assigned = Vec::new();
    for board in catalog.boards.iter().filter(|board| !board.archived) {
        for column in &board.columns {
            let done = column.role == "done";
            for card in &column.cards {
                let line = || CardLine {
                    key: card.key.clone(),
                    column: column.name.clone(),
                    title: card.title.clone(),
                    worktrees: card
                        .links
                        .iter()
                        .filter(|link| link.kind == "worktree")
                        .map(|link| link.target.clone())
                        .collect(),
                };
                if card
                    .links
                    .iter()
                    .any(|link| link.kind == "task" && tasks.contains(&link.target.as_str()))
                {
                    linked.push(line());
                } else if card.assignee == session && !done {
                    assigned.push(line());
                }
            }
        }
    }
    linked.extend(assigned);
    linked
}

/// How much a rendering keeps of what other commands can show.
#[derive(Clone, Copy)]
struct Detail {
    flows: bool,
    cards: bool,
    /// The budget for the text of all shown tasks, on top of the limit of each.
    task_text: usize,
}

/// The briefing as printed, within [`BRIEFING_LIMIT`]: when it is too long, the flow list
/// and then the card list become a count, and then the text of the tasks gives way to the
/// rules and the project's text, which no other command shows. Task bodies and card titles
/// come from other agents, so the text is made safe to print first, which can lengthen it.
fn compose(briefing: &Briefing<'_>) -> String {
    let print = |flows, cards, task_text| {
        terminal_safe(&render(
            briefing,
            Detail {
                flows,
                cards,
                task_text,
            },
        ))
    };
    for (flows, cards) in [(true, true), (false, true), (false, false)] {
        let text = print(flows, cards, usize::MAX);
        if length(&text) <= BRIEFING_LIMIT {
            return text;
        }
    }
    let bare = print(false, false, 0);
    let room = BRIEFING_LIMIT.saturating_sub(length(&bare) + QUOTED_BREAK);
    let text = print(false, false, room);
    if length(&text) <= BRIEFING_LIMIT {
        return text;
    }
    cut_to_limit(&bare)
}

fn length(text: &str) -> usize {
    text.encode_utf16().count()
}

/// What a line break costs in a quoted body: itself and the next line's `> `.
const QUOTED_BREAK: usize = 3;

/// The longest start of `text` that prints within `limit` UTF-16 units. Escapes and quoted
/// line breaks count at their printed length, or a short text could crowd out the rules.
fn fitting(text: &str, limit: usize) -> String {
    let mut used = 0;
    text.chars()
        .take_while(|c| {
            used += match c {
                '\n' => QUOTED_BREAK,
                c => length(&terminal_safe(c.encode_utf8(&mut [0; 4]))),
            };
            used <= limit
        })
        .collect()
}

/// The last resort, for what no limit bounds: long column or agent names, and rules with many
/// placeholders or escapes. Losing the end beats the app hiding the whole briefing.
fn cut_to_limit(text: &str) -> String {
    const NOTE: &str = "…\n\nThis briefing was too long; its end is missing.\n";
    let mut room = BRIEFING_LIMIT.saturating_sub(length(NOTE) + length(CLOSING));
    let body = text.strip_suffix(CLOSING).unwrap_or(text);
    let mut out: String = body
        .chars()
        .take_while(|c| match room.checked_sub(c.len_utf16()) {
            Some(left) => {
                room = left;
                true
            }
            None => false,
        })
        .collect();
    out.push_str(NOTE);
    out.push_str(CLOSING);
    out
}

#[expect(clippy::expect_used, reason = "formatting into a String cannot fail")]
fn render(briefing: &Briefing<'_>, detail: Detail) -> String {
    let mut out = String::from("# SlopWorld briefing\n");
    match briefing.project {
        Some(project) => writeln!(
            out,
            "You are the SlopWorld agent `{}` in project `{project}`.",
            briefing.session
        ),
        None => writeln!(out, "You are the SlopWorld agent `{}`.", briefing.session),
    }
    .expect("writing to a String cannot fail");

    match &briefing.tasks {
        Tasks::None => {}
        Tasks::One(id, task) => {
            out.push_str("\n## Your task\n");
            match task {
                Ok(task) => render_task(&mut out, id, task, detail.task_text),
                Err(error) => writeln!(out, "Task `{id}` could not be read: {error}")
                    .expect("writing to a String cannot fail"),
            }
        }
        Tasks::Several(tasks) => {
            writeln!(
                out,
                "\n## Your tasks\n{} tasks are open; pass `--id ID` to `slopctl task show`, \
                 `accept`, `progress`, `finish` and `fail`.",
                tasks.len()
            )
            .expect("writing to a String cannot fail");
            let shown = tasks.len().min(TASK_LIMIT);
            let mut room = detail.task_text;
            for (n, task) in tasks.iter().take(shown).enumerate() {
                // An even share of what is left, so short summaries leave more to the rest.
                room -= render_task_line(&mut out, task, room / (shown - n));
            }
            if tasks.len() > TASK_LIMIT {
                writeln!(
                    out,
                    "- {} more; `slopctl task list --received` lists all yours",
                    tasks.len() - TASK_LIMIT
                )
                .expect("writing to a String cannot fail");
            }
        }
        Tasks::Unreadable(error) => {
            writeln!(
                out,
                "\n## Your tasks\nYour tasks could not be read: {error}"
            )
            .expect("writing to a String cannot fail");
        }
    }

    match &briefing.cards {
        Ok(cards) if cards.is_empty() => {}
        Ok(cards) if !detail.cards => {
            let (count, them) = counted(cards.len(), "card");
            writeln!(
                out,
                "\n## Your cards\n{count}; `slopctl board show --assignee me` lists {them}."
            )
            .expect("writing to a String cannot fail");
        }
        Ok(cards) => {
            out.push_str("\n## Your cards\n");
            for card in cards.iter().take(CARD_LIMIT) {
                let title = clip(&card.title, TITLE_LIMIT);
                write!(out, "- {} ({}): {title}", card.key, card.column)
                    .expect("writing to a String cannot fail");
                if !card.worktrees.is_empty() {
                    write!(out, "; worktree {}", card.worktrees.join(", "))
                        .expect("writing to a String cannot fail");
                }
                out.push('\n');
            }
            if cards.len() > CARD_LIMIT {
                writeln!(
                    out,
                    "- {} more; `slopctl board show --assignee me` lists all yours",
                    cards.len() - CARD_LIMIT
                )
                .expect("writing to a String cannot fail");
            }
        }
        Err(error) => writeln!(out, "\n## Your cards\nThe board could not be read: {error}")
            .expect("writing to a String cannot fail"),
    }

    // It explains the card list, so it goes with it.
    if detail.cards && briefing.roles.as_ref().is_some_and(|roles| !roles.typed) {
        out.push_str("\nYour board has no column roles, so every card counts as open.");
        if briefing.roles.as_ref().is_some_and(|roles| roles.admin) {
            out.push_str(" Set column roles: `slopctl board column-role COLUMN ROLE`.");
        }
        out.push('\n');
    }

    render_rules(&mut out, &briefing.rules, briefing.roles.as_ref());
    let worker = briefing.rules.as_ref().is_ok_and(|rules| rules.worker);
    if worker || !detail.flows {
        count_flows(&mut out, briefing.flows.len());
    } else {
        render_flows(&mut out, &briefing.flows);
    }
    out.push_str(CLOSING);
    out
}

/// The fixed part, the caller's rules, then its project's text.
#[expect(clippy::expect_used, reason = "formatting into a String cannot fail")]
fn render_rules(
    out: &mut String,
    rules: &Result<BriefingReply, String>,
    roles: Option<&BoardRoles>,
) {
    out.push('\n');
    out.push_str(RULES);
    let reply = match rules {
        Ok(reply) => reply,
        Err(error) => {
            writeln!(
                out,
                "\nThe other rules could not be read: {}",
                one_line(error)
            )
            .expect("writing to a String cannot fail");
            return;
        }
    };
    for rule in &reply.rules {
        let text = fill_columns(&rule.text, roles);
        writeln!(out, "\n### {}\n{text}", rule.title).expect("writing to a String cannot fail");
    }
    if !reply.project.is_empty() {
        writeln!(out, "\n## Project instructions\n{}", reply.project)
            .expect("writing to a String cannot fail");
    }
}

/// `1 card` and `it`, `3 cards` and `them`.
fn counted(count: usize, what: &str) -> (String, &'static str) {
    if count == 1 {
        (format!("1 {what}"), "it")
    } else {
        (format!("{count} {what}s"), "them")
    }
}

/// The flows in one line: a worker has its task and rarely starts one.
fn count_flows(out: &mut String, flows: usize) {
    if flows > 0 {
        let (count, them) = counted(flows, "flow");
        out.push_str(&format!(
            "\n## Flows in this project\nThis project has {count}; `slopctl flow list` lists {them}.\n"
        ));
    }
}

/// Each flow's name and description, and for flows started explicitly the command that
/// starts one. Every field is written as one line ([`one_line`]): flows may be
/// agent-written, and their text must not open sections or rules of its own in the briefing.
fn render_flows(out: &mut String, flows: &[FlowSummary]) {
    if flows.is_empty() {
        return;
    }
    const HEADING: &str = "\n## Flows in this project\n";
    const HINT: &str = "`slopctl flow show NAME` explains one and its inputs.\n";
    let omitted = |count: usize| match count {
        0 => String::new(),
        _ => format!("- {count} more; `slopctl flow list` lists them\n"),
    };
    let mut entries = String::new();
    let mut shown = 0;
    for flow in flows.iter().take(FLOW_LIMIT) {
        let entry = flow_entry(flow);
        // Agent-written text must not crowd out the briefing: stop at the section budget,
        // the first entry included (escapes can make even one entry too long), and count
        // the rest rather than cut an entry (and its command) in the middle.
        let rest = omitted(flows.len() - shown - 1);
        let section = HEADING.len() + entries.len() + entry.len() + rest.len() + HINT.len();
        if section > FLOW_SECTION_LIMIT {
            break;
        }
        entries.push_str(&entry);
        shown += 1;
    }
    let rest = omitted(flows.len() - shown);
    out.extend([HEADING, &entries, &rest, HINT]);
}

/// One flow's lines, each field cut to its budget; the Start command is whole or left out.
fn flow_entry(flow: &FlowSummary) -> String {
    let mut out = String::new();
    let mut head = format!("- `{}`", clip(&flow.name, NAME_LIMIT));
    if flow.mode != "on" {
        head.push_str(&format!(
            " ({})",
            clip(&flow.mode.replace('_', " "), NAME_LIMIT)
        ));
    }
    let description = flow.description.trim().lines().next().unwrap_or("");
    if !description.is_empty() {
        head.push_str(&format!(": {}", clip(description, FIELD_LIMIT)));
    }
    push_line(&mut out, &head);
    if let Some(command) = start_command(flow).filter(|command| command.len() <= FIELD_LIMIT) {
        push_line(&mut out, &format!("  Start: `{command}`"));
    }
    out
}

/// `text` cut to `limit` characters with `…`.
fn clip(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let mut clipped: String = text.chars().take(limit).collect();
    clipped.push('…');
    clipped
}

fn push_line(out: &mut String, line: &str) {
    out.push_str(&one_line(line));
    out.push('\n');
}

/// `slopctl flow start deliver --worktree WORKTREE`: the required inputs as placeholders.
///
/// Agents copy this into a shell, and flow authors choose the names in it: the command is
/// suggested only for a flow that is on, started explicitly, with a valid flow name and
/// identifier input names, so nothing in it is shell syntax. Otherwise it is left out.
fn start_command(flow: &FlowSummary) -> Option<String> {
    let startable = flow.mode == "on"
        && flow
            .triggers
            .iter()
            .any(|trigger| trigger.r#type == "start");
    if !startable || !valid_name(&flow.name) {
        return None;
    }
    let mut command = format!("slopctl flow start {}", flow.name);
    for input in flow
        .inputs
        .iter()
        .filter(|input| input.default_json.is_none())
    {
        if !identifier(&input.name) {
            return None;
        }
        command.push_str(&format!(" --{} {}", input.name, input.name.to_uppercase()));
    }
    Some(command)
}

/// `[A-Za-z_][A-Za-z0-9_]*`, a Starlark identifier.
fn identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[expect(clippy::expect_used, reason = "formatting into a String cannot fail")]
fn render_task(out: &mut String, id: &str, task: &Value, room: usize) {
    let text = |key: &str| task[key].as_str().unwrap_or("?");
    writeln!(
        out,
        "`{id}` from `{}`, status {}.",
        text("from"),
        text("status")
    )
    .expect("writing to a String cannot fail");
    let body = task["body"].as_str().unwrap_or("").trim();
    let shown = fitting(body, room.min(TASK_BODY_LIMIT));
    for line in shown.lines() {
        writeln!(out, "> {line}").expect("writing to a String cannot fail");
    }
    let cut = shown.len() < body.len();
    if cut {
        out.push_str("> …\n");
    }
    if task["status"].as_str() == Some(task_status::QUEUED) {
        out.push_str(START_TASK);
    } else if cut {
        out.push_str("Read the rest with `slopctl task show`.\n");
    }
}

/// One task's line with its summary cut to `room`; returns how much of it the summary took.
#[expect(clippy::expect_used, reason = "formatting into a String cannot fail")]
fn render_task_line(out: &mut String, task: &Value, room: usize) -> usize {
    let text = |key: &str| task[key].as_str().unwrap_or("?");
    let first = task["body"]
        .as_str()
        .unwrap_or("")
        .trim()
        .lines()
        .next()
        .unwrap_or("");
    let shown = fitting(first, room.min(SUMMARY_LIMIT));
    let more = if shown.len() < first.len() { "…" } else { "" };
    writeln!(
        out,
        "- `{}` from `{}`, status {}: {shown}{more}",
        text("id"),
        text("from"),
        text("status")
    )
    .expect("writing to a String cannot fail");
    length(&terminal_safe(&shown))
}

#[cfg(test)]
#[path = "prime_tests.rs"]
mod tests;
