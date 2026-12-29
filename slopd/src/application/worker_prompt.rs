//! Compose the first worker turn once, including on direct starts of queued workers.
use crate::config::SessionCfg;
use crate::session::SessionRuntime;
use crate::shared::briefing::BRIEFING_LIMIT;
use crate::tasks::{Status, Task};
use anyhow::{Context, Result};

pub(crate) async fn initial(
    sessions: &SessionRuntime,
    session: &SessionCfg,
) -> Result<Option<String>> {
    if !session.worker {
        return Ok(None);
    }
    let Some(task) = sessions
        .task_store()
        .task_any_async(&session.task_id)
        .await?
    else {
        return Ok(None);
    };
    if !fresh(&task) {
        return Ok(None);
    }
    let config = sessions.config().await;
    let project = config
        .project(&session.project)
        .context("Worker project disappeared")?;
    let checkout = if matches!(session.worktree.as_str(), "" | "main") {
        None
    } else {
        let tree = sessions
            .worktree_records()
            .worktrees
            .into_iter()
            .find(|tree| tree.id == session.worktree)
            .context("Worker worktree disappeared")?;
        let branch = crate::worktrees::git(
            std::path::Path::new(&tree.path),
            &["rev-parse", "--abbrev-ref", "HEAD"],
        )
        .await?;
        Some((tree.name, branch))
    };
    let (text, closing_start) = compose(&task, checkout, &project.instructions);
    let prompt = text.clone();
    let identity = session.state_id.clone();
    sessions
        .task_store()
        .run(move |tasks| tasks.accept_worker(&task.id, &identity, prompt, closing_start))
        .await?;
    Ok(Some(text))
}

fn fresh(task: &Task) -> bool {
    task.turn.is_some()
        && task.worker.is_some()
        && task.status == Status::Queued
        && task.history.is_empty()
}

pub(super) fn compose(
    task: &Task,
    checkout: Option<(String, String)>,
    instructions: &str,
) -> (String, usize) {
    let mut text = task.body.clone();
    if let Some(card) = task
        .turn
        .as_ref()
        .and_then(|turn| turn.card_text.as_deref())
    {
        text.push_str("\n\n");
        text.push_str(card);
    }
    if !instructions.trim().is_empty() {
        text.push_str("\n\n");
        text.push_str(instructions);
    }
    text.push_str("\n\n");
    let mut closing_start = text.len();
    if let Some((name, branch)) = checkout {
        text.push_str(&format!("You are in the worktree {name}"));
        if branch != "HEAD" {
            text.push_str(&format!(" on branch {branch}"));
        }
        text.push_str(". If you change files, commit them there.\n");
    }
    text.push_str("Your last message is returned to whoever gave you this task, so put the full result in it. ");
    if task.worker.as_ref().is_some_and(|worker| worker.durable) {
        text.push_str("If you need a decision, ask for it in that message and stop.");
    } else {
        text.push_str("If something is unclear, choose and say what you assumed.");
    }
    if !task.result.is_empty() {
        text.push_str("\nSupply every required field with `");
        let command = super::worker_turn::command(task);
        // A declaration may have an unlimited number of choices. If they
        // would crowd out the prompt, list them before the closing block.
        if command.encode_utf16().count() > BRIEFING_LIMIT / 2 {
            let mut choices = String::new();
            for field in task.result.iter().filter(|field| !field.choices.is_empty()) {
                choices.push_str(&format!(
                    "Allowed values for {}: {}\n",
                    field.name,
                    field.choices.join("|")
                ));
            }
            choices.push('\n');
            text.insert_str(closing_start, &choices);
            closing_start += choices.len();
            text.push_str(&super::worker_turn::field_template(task, false));
        } else {
            text.push_str(&command);
        }
        text.push_str("`.");
    }
    (text, closing_start)
}

/// Return the saved launch snapshot, never a reconstruction from today's card or settings.
pub(crate) fn reprint(task: Task, identity: &str, full: bool) -> Option<String> {
    const READ: &str = "\n\n[Prompt shortened. Run `slopctl worker-prompt` to read the full task, card and project instructions.]\n\n";
    if !task.recipient_is(identity) || task.status.is_terminal() || task.status == Status::Checking
    {
        return None;
    }
    let turn = task.turn?;
    let prompt = turn.prompt;
    if prompt.is_empty() {
        return None;
    }
    if full || prompt.encode_utf16().count() <= BRIEFING_LIMIT {
        return Some(prompt);
    }
    let (body, closing) = prompt.split_at_checked(turn.closing_start)?;
    let room = BRIEFING_LIMIT.saturating_sub(READ.encode_utf16().count());
    let Some(mut remaining) = room.checked_sub(closing.encode_utf16().count()) else {
        // An older snapshot may have no saved closing boundary.
        return Some(READ.trim().to_owned());
    };
    let prefix: String = body
        .chars()
        .take_while(|c| {
            if c.len_utf16() > remaining {
                return false;
            }
            remaining -= c.len_utf16();
            true
        })
        .collect();
    Some(format!("{prefix}{READ}{closing}"))
}
