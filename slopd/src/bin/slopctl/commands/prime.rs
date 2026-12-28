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
use super::flow::list_flows;
use super::task::open_received;
use crate::shared::briefing;
use crate::shared::protocol::{enums::task_status, routes};
use crate::shared::wire::{BoardCatalog, BriefingCheckout, BriefingReply};
use serde_json::{Value, json};
use std::fmt::Write;

/// Claude Code replaces hook output over 10,000 characters with a file path and a short
/// preview (code.claude.com/docs/en/hooks), so the briefing stays below that. Counted in
/// UTF-16 units, the larger count wherever the two differ.
const BRIEFING_LIMIT: usize = 9900;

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
    /// How many flows the caller's project has; 0 also when they could not be read, since the
    /// section only informs and agents without the flows permission see none.
    flows: usize,
}

/// The names of the caller's board columns that the rules refer to by role. An untyped
/// board has none, and the rules get a generic wording.
#[derive(Debug, Default, PartialEq, Eq)]
struct BoardRoles {
    typed: bool,
    /// The caller may set column roles.
    admin: bool,
    in_progress: Option<String>,
    review: Option<String>,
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
            review: named("review"),
            blocked: named("blocked"),
        })
    }
}

/// `text` with `{{ in_progress }}`, `{{ review }}` and `{{ blocked }}` replaced by the board's
/// column names, or by a generic wording without one. Other placeholders stay as written.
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
            "review" => (
                roles.and_then(|roles| roles.review.as_deref()),
                "the board's review column",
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
    let worktree = rules
        .as_ref()
        .ok()
        .and_then(|rules| rules.checkout.as_ref())
        .map_or("", |checkout| checkout.id.as_str());
    let cards = catalog.map(|catalog| open_cards(&catalog, session, &tasks.ids(), worktree));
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

/// How many flows the project has, for agents in a project; none on any failure.
fn project_flows(endpoint: &Endpoint, session: &str, project: Option<&str>) -> usize {
    project
        .and_then(|project| list_flows(endpoint, session, Some(project)).ok())
        .map_or(0, |flows| flows.len())
}

/// Cards on active boards linked to the shown tasks, then the caller's other cards and those
/// linked to its worktree outside the done-role column, in board order. The main checkout is
/// everyone's, so its cards are not the caller's. Nothing guesses a role from a column's name:
/// on an untyped board every card is open.
fn open_cards(
    catalog: &BoardCatalog,
    session: &str,
    tasks: &[&str],
    worktree: &str,
) -> Vec<CardLine> {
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
                let links_to = |kind: &str, targets: &[&str]| {
                    card.links
                        .iter()
                        .any(|link| link.kind == kind && targets.contains(&link.target.as_str()))
                };
                let here = !worktree.is_empty() && links_to("worktree", &[worktree]);
                if links_to("task", tasks) {
                    linked.push(line());
                } else if (card.assignee == session || here) && !done {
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
    cards: bool,
    /// The budget for the text of all shown tasks, on top of the limit of each.
    task_text: usize,
}

/// The briefing as printed, within [`BRIEFING_LIMIT`]: when it is too long, the card list
/// becomes a count, and then the text of the tasks gives way to the rules and the project's
/// text, which no other command shows. Task bodies and card titles
/// come from other agents, so the text is made safe to print first, which can lengthen it.
fn compose(briefing: &Briefing<'_>) -> String {
    let print = |cards, task_text| terminal_safe(&render(briefing, Detail { cards, task_text }));
    for cards in [true, false] {
        let text = print(cards, usize::MAX);
        if length(&text) <= BRIEFING_LIMIT {
            return text;
        }
    }
    let bare = print(false, 0);
    let room = BRIEFING_LIMIT.saturating_sub(length(&bare) + QUOTED_BREAK);
    let text = print(false, room);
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
    push_situation(&mut out, briefing);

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
            let (count, _) = counted(cards.len(), "card");
            writeln!(
                out,
                "\n## Your cards\n{count}; `slopctl board show --assignee me` lists those assigned to you."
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
                    "- {} more; `slopctl board show --assignee me` lists those assigned to you",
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
    count_flows(&mut out, briefing.flows);
    out.push_str(CLOSING);
    out
}

/// Where the caller works, and that it has no task or card where the sections below would
/// just be missing.
fn push_situation(out: &mut String, briefing: &Briefing<'_>) {
    let checkout = briefing.rules.as_ref().ok();
    if let Some(checkout) = checkout.and_then(|rules| rules.checkout.as_ref()) {
        out.push_str(&place(checkout));
    }
    let no_cards = briefing.cards.as_ref().is_ok_and(Vec::is_empty);
    match (&briefing.tasks, no_cards) {
        (Tasks::None, true) => out.push_str("You have no open task and no cards.\n"),
        (Tasks::None, false) => out.push_str("You have no open task.\n"),
        _ => {}
    }
}

/// Where the caller works. The rules say what it may do there.
fn place(checkout: &BriefingCheckout) -> String {
    if checkout.id.is_empty() {
        return "You are in the project's main checkout.\n".to_owned();
    }
    let id = one_line(&checkout.id);
    match checkout.name.as_str() {
        "" => format!("You are in worktree `{id}`.\n"),
        name => format!("You are in worktree `{}` (ID `{id}`).\n", one_line(name)),
    }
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

/// The flows in one line: most are the user's to start, and `flow list` describes them.
fn count_flows(out: &mut String, flows: usize) {
    if flows > 0 {
        let (count, them) = counted(flows, "flow");
        out.push_str(&format!(
            "\n## Flows in this project\nThis project has {count}; `slopctl flow list` lists {them}. \
             Start one only when the user or your task asks for it.\n"
        ));
    }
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
