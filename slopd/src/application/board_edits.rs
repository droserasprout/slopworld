//! Board edits as a caller makes them (HTTP handlers and flow runs): the worktrees a link
//! or a review may name, and the retry that pins review heads read outside the writer
//! lock. The board store (`boards`) applies the edit and never reads worktree records;
//! callers check access before they get here.
use super::Application;
use super::boards::{Editor, ReviewHead, ReviewHeads, WorktreeTarget};
use crate::shared::wire;
use anyhow::Result;

/// Applies `edit` as `editor` names it (its worktrees are filled here), at most once per
/// `token` when one is given (a flow run's call).
pub(crate) async fn apply(
    app: &Application,
    projects: Vec<(String, String)>,
    edit: wire::BoardEdit,
    mut editor: Editor,
    token: Option<String>,
) -> Result<wire::BoardCatalog> {
    let boards = &app.services.boards;
    let review = matches!(edit.action.as_str(), "move-card" | "restore-card")
        || (edit.action == "link" && edit.kind == "worktree");
    let config = app.config_authority.read_config().await;
    editor.worktrees = link_worktrees(app, &config, &edit.board, review);
    drop(config);
    loop {
        let result = match &token {
            Some(token) => {
                boards
                    .run_once(
                        projects.clone(),
                        edit.clone(),
                        editor.clone(),
                        token.clone(),
                    )
                    .await
            }
            None => {
                boards
                    .run(projects.clone(), Some((edit.clone(), editor.clone())))
                    .await
            }
        };
        let Some(needed) = result
            .as_ref()
            .err()
            .and_then(|error| error.downcast_ref::<ReviewHeads>())
        else {
            return result;
        };
        if !review {
            return result;
        }
        read_heads(&mut editor.worktrees, &needed.0).await;
    }
}

/// The checkouts of a board's project, which a worktree link on it may name: the main
/// checkout as `main`, as sessions and clients name it, then each worktree record.
fn link_worktrees(
    app: &Application,
    config: &crate::config::Config,
    board: &str,
    review: bool,
) -> Vec<WorktreeTarget> {
    let Some(project) = config
        .projects
        .iter()
        .find(|project| !board.is_empty() && project.id == board)
    else {
        return Vec::new();
    };
    let main = WorktreeTarget {
        id: "main".into(),
        name: "main".into(),
        path: crate::config::expand(&project.dir),
        head: ReviewHead::Unavailable,
    };
    let records = app.workspace.configuration.records.worktrees().worktrees;
    let trees = records
        .into_iter()
        .filter(|tree| tree.project_id == board)
        .map(|tree| WorktreeTarget {
            id: tree.id,
            name: tree.name,
            path: tree.path,
            head: if review && tree.phase == crate::worktrees::WorktreePhase::Ready {
                ReviewHead::Pending
            } else {
                ReviewHead::Unavailable
            },
        });
    std::iter::once(main).chain(trees).collect()
}

/// Read the ready worktrees the board transaction asked to pin, without holding its
/// writer lock. Git failures leave those heads unavailable, just as a non-ready record.
async fn read_heads(worktrees: &mut [WorktreeTarget], needed: &[String]) {
    use futures::StreamExt;
    let paths: Vec<_> = worktrees
        .iter()
        .enumerate()
        .filter(|(_, tree)| tree.head == ReviewHead::Pending && needed.contains(&tree.id))
        .map(|(index, tree)| (index, tree.path.clone()))
        .collect();
    let heads: Vec<_> = futures::stream::iter(paths)
        .map(|(index, path)| async move {
            let head = crate::worktrees::git(
                std::path::Path::new(&path),
                &["rev-parse", "--verify", "HEAD^{commit}"],
            )
            .await
            .unwrap_or_default();
            (index, head)
        })
        .buffered(8)
        .collect()
        .await;
    for (index, head) in heads {
        if let Some(tree) = worktrees.get_mut(index) {
            tree.head = if head.is_empty() {
                ReviewHead::Unavailable
            } else {
                ReviewHead::Known(head)
            };
        }
    }
}
