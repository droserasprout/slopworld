//! The agent briefing: who the caller is, its current task and cards, and how work is
//! done in SlopWorld. App presets run it as a session-start hook, which both Claude Code
//! and Codex repeat after compaction, so the briefing survives long sessions. Hooks
//! add plain stdout to the agent's context; every section degrades to one line and the
//! command never fails, because a failed hook would only leave the agent unbriefed.

use super::super::format::{one_line, print_json, terminal_safe};
use super::super::http::{Endpoint, request};
use super::board::fetch;
use super::common::encode_component;
use super::flow::{list_flows, valid_name};
use super::flow_inputs::describe_kind;
use super::task::open_received;
use crate::shared::protocol::routes;
use crate::shared::wire::{BoardCatalog, FlowInput, FlowSummary};
use serde_json::{Value, json};
use std::fmt::Write;

/// Longer task bodies end with a pointer to `task show`; the briefing stays small.
const TASK_BODY_LIMIT: usize = 800;
/// More cards than this end with a count and a pointer to `board show --assignee me`,
/// which lists every card assigned to the caller, Done included.
const CARD_LIMIT: usize = 8;

const FLOW: &str = "\
## How work is done in SlopWorld
- Worktrees: work in a worktree, never in the project's main checkout. Create one with \
`slopctl worktree create --name NAME --base BRANCH`; remove it with `slopctl worktree remove ID`, \
the ID from `slopctl worktree list` (if it refuses, clear ignored build output with \
`git clean -fdX` first). Do not use `git worktree` or your app's own worktree tools. One \
worktree may serve several related cards.
- Delegation: hand work to another agent with `slopctl worker spawn`, not your app's \
built-in subagents. Keep the task ID and run `slopctl task wait ID` until the task ends, \
without short timeouts; do not poll `task show`, `task list` or `status`.
- Assigned task: `slopctl task show`, then `slopctl task accept`. Report with `slopctl task \
progress NOTE` and end with `slopctl task finish RESULT` or `slopctl task fail REASON`. \
Without `--id ID` these act on your one open task; with several open, pass `--id ID`. \
When the project gates finishes, `task finish` runs its checks; the task shows `checking`, \
and a failure comes back as your next input.
- Board: read a card with `slopctl board card KEY`; take one with `slopctl board assign KEY` \
(one assignee per card) and move it to the board's in-progress column. Plan as checklist \
items (`board check-add`) and tick them as they land (`board check`). Link the worktree, \
related cards and tasks as soon as they exist. Comment only what a later reader needs: \
decisions, findings that change the plan, what was left out; no narration, no restating the \
diff. A finding outside the card's scope is a new card: file it in one call, \
`slopctl board add-card COLUMN TITLE --description-file FILE --label NAME --priority LEVEL \
--link card:KEY`, and take its key from the first line printed; never guess the next key. \
Blocked or needing a decision: ask the user with `slopctl decision ask TEXT --choice A \
--choice B`, move the card to the board's blocked column while you wait, and wait for the \
answer with `slopctl decision wait ID`; do not guess.

Details: `slopctl COMMAND --help`. Run `slopctl prime` again to refresh this briefing.
";

/// More flows than this end with a count and a pointer to `flow list`.
const FLOW_LIMIT: usize = 12;
/// The flows section's budget in bytes; flows past it are counted, not shown.
const FLOW_SECTION_LIMIT: usize = 3000;
/// Per-field budgets in characters for flow text in the briefing.
const FIELD_LIMIT: usize = 200;
const NAME_LIMIT: usize = 40;
const DEFAULT_LIMIT: usize = 40;

/// More open tasks than this end with a count and a pointer to `task list --received`.
const TASK_LIMIT: usize = 8;
/// One-line summaries of open tasks are cut here.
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
    /// Flows of the caller's project; empty when there are none or they could not be read,
    /// since the section only informs and agents without the flows permission see none.
    flows: Vec<FlowSummary>,
}

/// The names of the caller's board columns that the flow refers to by role. An untyped
/// board has none, and the flow keeps its generic wording.
#[derive(Debug, Default, PartialEq, Eq)]
struct BoardRoles {
    typed: bool,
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
            in_progress: named("in_progress"),
            blocked: named("blocked"),
        })
    }

    /// The flow with role phrases replaced by the board's real column names.
    fn flow(&self) -> String {
        let mut flow = FLOW.to_owned();
        if let Some(name) = &self.in_progress {
            flow = flow.replace("the board's in-progress column", &format!("*{name}*"));
        }
        if let Some(name) = &self.blocked {
            flow = flow.replace("the board's blocked column", &format!("*{name}*"));
        }
        flow
    }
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
    let cards = catalog.map(|catalog| open_cards(&catalog, session, &tasks.ids()));
    let flows = project_flows(endpoint, session, project.as_deref());
    let text = render(&Briefing {
        session,
        project: project.as_deref(),
        tasks,
        cards,
        roles,
        flows,
    });
    if json_output {
        print_json(&json!({ "briefing": text }));
    } else {
        // Task bodies and card titles come from other agents.
        out!("{}", terminal_safe(&text));
    }
    Ok(())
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

#[expect(clippy::expect_used, reason = "formatting into a String cannot fail")]
fn render(briefing: &Briefing<'_>) -> String {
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
                Ok(task) => render_task(&mut out, id, task),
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
            for task in tasks.iter().take(TASK_LIMIT) {
                render_task_line(&mut out, task);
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
        Ok(cards) => {
            out.push_str("\n## Your cards\n");
            for card in cards.iter().take(CARD_LIMIT) {
                write!(out, "- {} ({}): {}", card.key, card.column, card.title)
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

    render_flows(&mut out, &briefing.flows);

    if briefing.roles.as_ref().is_some_and(|roles| !roles.typed) {
        out.push_str(
            "\nYour board has no column roles, so every card counts as open. \
             Set column roles: `slopctl board column-role COLUMN ROLE`.\n",
        );
    }
    out.push('\n');
    match &briefing.roles {
        Some(roles) => out.push_str(&roles.flow()),
        None => out.push_str(FLOW),
    }
    out
}

/// What happens to the agent's work: each flow's triggers and inputs, and for flows started
/// explicitly the command that starts one. Every field is written as one line
/// ([`one_line`]): flows may be agent-written, and their text must not open sections or
/// rules of its own in the briefing.
fn render_flows(out: &mut String, flows: &[FlowSummary]) {
    if flows.is_empty() {
        return;
    }
    out.push_str("\n## Flows in this project\n");
    let mut section = 0;
    let mut shown = 0;
    for flow in flows.iter().take(FLOW_LIMIT) {
        let entry = flow_entry(flow);
        // Agent-written text must not crowd out the briefing: stop at the section budget,
        // the first entry included (escapes can make even one entry too long), and count
        // the rest rather than cut an entry (and its command) in the middle.
        if section + entry.len() > FLOW_SECTION_LIMIT {
            break;
        }
        section += entry.len();
        shown += 1;
        out.push_str(&entry);
    }
    if flows.len() > shown {
        push_line(
            out,
            &format!(
                "- {} more; `slopctl flow list` lists them",
                flows.len() - shown
            ),
        );
    }
    out.push_str(
        "Start a flow with `slopctl flow start NAME --INPUT VALUE`, for example \
         `slopctl flow start deliver --worktree W`; `slopctl flow show NAME` explains one, \
         `slopctl flow runs NAME` follows its runs.\n",
    );
}

/// One flow's lines, each field cut to its budget. A cut field ends with `…` and the
/// entry then points to `flow show`; the Start command is whole or left out.
fn flow_entry(flow: &FlowSummary) -> String {
    let mut out = String::new();
    let mut cut = false;
    let mut head = format!("- `{}`", clip(&flow.name, NAME_LIMIT, &mut cut));
    if flow.mode != "on" {
        head.push_str(&format!(
            " ({})",
            clip(&flow.mode.replace('_', " "), NAME_LIMIT, &mut cut)
        ));
    }
    let description = flow.description.trim().lines().next().unwrap_or("");
    if !description.is_empty() {
        head.push_str(&format!(": {}", clip(description, FIELD_LIMIT, &mut cut)));
    }
    push_line(&mut out, &head);
    let triggers: Vec<&str> = flow
        .triggers
        .iter()
        .map(|trigger| trigger.summary.as_str())
        .collect();
    if !triggers.is_empty() {
        let triggers = clip(&triggers.join(", "), FIELD_LIMIT, &mut cut);
        push_line(&mut out, &format!("  Runs on: {triggers}"));
    }
    if !flow.inputs.is_empty() {
        let inputs: Vec<String> = flow
            .inputs
            .iter()
            .map(|input| input_text(input, &mut cut))
            .collect();
        let inputs = clip(&inputs.join("; "), FIELD_LIMIT, &mut cut);
        push_line(&mut out, &format!("  Inputs: {inputs}"));
    }
    if let Some(command) = start_command(flow).filter(|command| command.len() <= FIELD_LIMIT) {
        push_line(&mut out, &format!("  Start: `{command}`"));
    }
    // The name is repeated whole only when it is short and safe to paste.
    if cut && valid_name(&flow.name) && flow.name.len() <= NAME_LIMIT {
        push_line(
            &mut out,
            &format!("  Details: `slopctl flow show {}`", flow.name),
        );
    }
    out
}

/// `text` cut to `limit` characters with `…`, noting the cut in `cut`.
fn clip(text: &str, limit: usize, cut: &mut bool) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    *cut = true;
    let mut clipped: String = text.chars().take(limit).collect();
    clipped.push('…');
    clipped
}

fn push_line(out: &mut String, line: &str) {
    out.push_str(&one_line(line));
    out.push('\n');
}

/// `worktree` (worktree, required), `agent` (agent, default: you).
fn input_text(input: &FlowInput, cut: &mut bool) -> String {
    let default = match input.default_json.as_deref() {
        None => "required".to_owned(),
        Some("\"attached\"") if input.kind == "agent" => "default: you".to_owned(),
        Some(json) => format!("default {}", clip(json, DEFAULT_LIMIT, cut)),
    };
    format!(
        "`{}` ({}, {default})",
        clip(&input.name, NAME_LIMIT, cut),
        clip(&describe_kind(input), NAME_LIMIT, cut)
    )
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
fn render_task(out: &mut String, id: &str, task: &Value) {
    let text = |key: &str| task[key].as_str().unwrap_or("?");
    writeln!(
        out,
        "`{id}` from `{}`, status {}.",
        text("from"),
        text("status")
    )
    .expect("writing to a String cannot fail");
    let body = task["body"].as_str().unwrap_or("").trim();
    if body.is_empty() {
        return;
    }
    let shown: String = body.chars().take(TASK_BODY_LIMIT).collect();
    for line in shown.lines() {
        writeln!(out, "> {line}").expect("writing to a String cannot fail");
    }
    if shown.len() < body.len() {
        out.push_str("> …\nRead the rest with `slopctl task show`.\n");
    }
}

#[expect(clippy::expect_used, reason = "formatting into a String cannot fail")]
fn render_task_line(out: &mut String, task: &Value) {
    let text = |key: &str| task[key].as_str().unwrap_or("?");
    let first = task["body"]
        .as_str()
        .unwrap_or("")
        .trim()
        .lines()
        .next()
        .unwrap_or("");
    let mut summary: String = first.chars().take(SUMMARY_LIMIT).collect();
    if summary.len() < first.len() {
        summary.push('…');
    }
    writeln!(
        out,
        "- `{}` from `{}`, status {}: {summary}",
        text("id"),
        text("from"),
        text("status")
    )
    .expect("writing to a String cannot fail");
}

#[cfg(test)]
#[path = "prime_tests.rs"]
mod tests;
