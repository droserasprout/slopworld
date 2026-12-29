//! Compose the first worker turn once, including on direct starts of queued workers.
use crate::config::SessionCfg;
use crate::session::SessionRuntime;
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
    let text = compose(&task, checkout, &project.instructions);
    let prompt = text.clone();
    let identity = session.state_id.clone();
    sessions
        .task_store()
        .run(move |tasks| tasks.accept_worker(&task.id, &identity, prompt))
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
) -> String {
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
    if let Some((name, branch)) = checkout {
        text.push_str(&format!("You are in the worktree {name}"));
        if branch != "HEAD" {
            text.push_str(&format!(" on branch {branch}"));
        }
        text.push_str(". Commit your work there.\n");
    }
    text.push_str("Your last message is returned to whoever gave you this task, so put the full result in it. ");
    if task.worker.as_ref().is_some_and(|worker| worker.durable) {
        text.push_str("If you need a decision, ask for it in that message and stop.");
    } else {
        text.push_str("If something is unclear, choose and say what you assumed.");
    }
    if !task.result.is_empty() {
        text.push_str("\nSupply every required field with `");
        text.push_str(&super::worker_turn::command(task));
        text.push_str("`.");
    }
    text
}
