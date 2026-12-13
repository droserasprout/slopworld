//! The agent briefing: who the caller is, its current task and cards, and how work is
//! done in SlopWorld. App presets run it as a session-start hook, which both Claude Code
//! and Codex repeat after compaction, so the briefing survives long sessions. Hooks
//! add plain stdout to the agent's context; every section degrades to one line and the
//! command never fails, because a failed hook would only leave the agent unbriefed.

use super::super::format::print_json;
use super::super::http::{Endpoint, request};
use super::board::fetch;
use super::common::encode_component;
use crate::shared::protocol::routes;
use crate::shared::wire::BoardCatalog;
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
without short timeouts; do not poll `task list` or `task status`.
- Assigned task: `slopctl task show`, then `slopctl task accept`. Report with `slopctl task \
progress NOTE` and end with `slopctl task finish RESULT` or `slopctl task fail REASON`.
- Board: read a card with `slopctl board card KEY`; take one with `slopctl board assign KEY` \
(one assignee per card) and move it to the board's in-progress column. Plan as checklist \
items (`board check-add`) and tick them as they land (`board check`). Link the worktree, \
related cards and tasks as soon as they exist. Comment only what a later reader needs: \
decisions, findings that change the plan, what was left out; no narration, no restating the \
diff. A finding outside the card's scope is a new card: file it in one call, \
`slopctl board add-card COLUMN TITLE --description-file FILE --label NAME --priority LEVEL \
--link card:KEY`, and take its key from the first line printed; never guess the next key. \
Blocked or needing a decision: comment the question and move the card to the board's \
blocked column; do not guess.

Details: `slopctl COMMAND --help`. Run `slopctl prime` again to refresh this briefing.
";

/// What the briefing knows; a section that could not be read carries its error.
#[derive(Debug)]
struct Briefing<'a> {
    session: &'a str,
    project: Option<&'a str>,
    task: Option<(&'a str, Result<Value, String>)>,
    cards: Result<Vec<CardLine>, String>,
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
    let task = task.map(|id| {
        let path = routes::TASK.replace(":id", &encode_component(id));
        let reply = request(endpoint, session, "GET", &path, None).and_then(|v| {
            v.get("task")
                .cloned()
                .ok_or_else(|| "response is missing task".to_string())
        });
        (id, reply)
    });
    let cards = fetch(endpoint, session, false)
        .map(|catalog| open_cards(&catalog, session, task.as_ref().map(|(id, _)| *id)));
    let text = render(&Briefing {
        session,
        project: project.as_deref(),
        task,
        cards,
    });
    if json_output {
        print_json(&json!({ "briefing": text }));
    } else {
        out!("{text}");
    }
    Ok(())
}

/// Cards on active boards linked to the current task, then the caller's other cards
/// outside a column named Done, in board order.
fn open_cards(catalog: &BoardCatalog, session: &str, task: Option<&str>) -> Vec<CardLine> {
    let mut linked = Vec::new();
    let mut assigned = Vec::new();
    for board in catalog.boards.iter().filter(|board| !board.archived) {
        for column in &board.columns {
            let done = column.name.trim().eq_ignore_ascii_case("done");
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
                if task.is_some_and(|id| {
                    card.links
                        .iter()
                        .any(|link| link.kind == "task" && link.target == id)
                }) {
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

    if let Some((id, task)) = &briefing.task {
        out.push_str("\n## Your task\n");
        match task {
            Ok(task) => render_task(&mut out, id, task),
            Err(error) => writeln!(out, "Task `{id}` could not be read: {error}")
                .expect("writing to a String cannot fail"),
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

    out.push('\n');
    out.push_str(FLOW);
    out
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

#[cfg(test)]
#[path = "prime_tests.rs"]
mod tests;
