//! Shared, authenticated board operations. The session read lease stabilizes the
//! project catalog through commit even when the caller disconnects.
use super::{ApiResult, App, Cap, Proto, err, wire};
use crate::application::boards::{Action, Editor, Read};
use crate::config::{AgentPermissions, BoardAccess};
use axum::{
    Extension,
    extract::{Path, Query, State},
    http::StatusCode,
};

/// An agent's board permissions and its own project; `None` for the host.
type Scope = Option<(AgentPermissions, Option<String>)>;

#[derive(Default, serde::Deserialize)]
pub(crate) struct BoardFilter {
    pub(crate) task: Option<String>,
    /// A revision from an earlier read; an equal current one answers `unchanged`.
    pub(crate) since: Option<String>,
    /// Include archived cards, under each column's `archived_cards`.
    #[serde(default)]
    pub(crate) archived: bool,
    /// Answer an older `since` with only the cards changed since it.
    #[serde(default)]
    pub(crate) delta: bool,
    /// Leave out comments and activity.
    #[serde(default)]
    pub(crate) summary: bool,
    /// Comma-separated card IDs or keys: only those cards, and summaries of the cards
    /// they link to.
    pub(crate) card: Option<String>,
}
pub(crate) async fn get_boards(
    State(app): State<App>,
    Extension(cap): Extension<Cap>,
    Query(filter): Query<BoardFilter>,
) -> ApiResult<wire::BoardCatalog> {
    access(app, cap, Request::Read(filter)).await
}

pub(crate) async fn edit_board(
    State(app): State<App>,
    Extension(cap): Extension<Cap>,
    Proto(edit): Proto<wire::BoardEdit>,
) -> ApiResult<wire::BoardCatalog> {
    access(app, cap, Request::Edit(Box::new(edit))).await
}

enum Request {
    Read(BoardFilter),
    Edit(Box<wire::BoardEdit>),
}

async fn access(app: App, cap: Cap, request: Request) -> ApiResult<wire::BoardCatalog> {
    app.sessions
        .clone()
        .owned_session_read_operation(async move {
            let config = app.config_authority.read_config().await;
            let projects = crate::application::boards::identities(&config);
            let edit = match &request {
                Request::Edit(edit) => Some(&**edit),
                Request::Read(_) => None,
            };
            drop(config);
            let scope = agent_scope(&app, &cap, &projects, edit).await?;
            let is_edit = edit.is_some();
            let boards = &app.services.boards;
            let mut catalog = match request {
                // A scoped read names the boards the agent sees, so the store filters
                // them and folds them into the revision.
                Request::Read(filter) => {
                    let read = Read {
                        task: filter.task,
                        archived: filter.archived,
                        known: filter.since,
                        delta: filter.delta,
                        summary: filter.summary,
                        cards: filter
                            .card
                            .iter()
                            .flat_map(|list| list.split(','))
                            .map(str::trim)
                            .filter(|reference| !reference.is_empty())
                            .map(str::to_owned)
                            .collect(),
                        visible: scope.as_ref().and_then(|(permissions, project)| {
                            permissions.seen_boards(project.as_deref())
                        }),
                    };
                    boards.read(projects, read).await
                }
                Request::Edit(edit) => {
                    // Resolved under this operation's lease, while the name is the caller's.
                    let actor =
                        crate::application::flow_events::admitted(&app.sessions, &cap, "").await;
                    let editor = Editor::new(actor, Vec::new());
                    crate::application::board_edits::apply(&app, projects, *edit, editor, None)
                        .await
                }
            }
            .map_err(|e| err(StatusCode::CONFLICT, e))?;
            let level = scope
                .as_ref()
                .map_or(BoardAccess::Admin, |(p, _)| p.board_access);
            catalog.can_write = level >= BoardAccess::Write;
            catalog.can_admin = level == BoardAccess::Admin;
            catalog.own_board = scope
                .as_ref()
                .and_then(|(_, project)| project.clone())
                .unwrap_or_default();
            // Reads are filtered in the store; an edit's reply is filtered here and
            // carries no revision, as its scope is not part of it.
            if let Some((permissions, project)) = scope.filter(|_| is_edit) {
                catalog.revision.clear();
                catalog
                    .boards
                    .retain(|b| permissions.sees_board(&b.id, project.as_deref()));
            }
            Ok(Proto(catalog))
        })
        .await
}
/// Check an agent caller against the access an edit (or a read) needs and the edit's board.
async fn agent_scope(
    app: &App,
    cap: &Cap,
    projects: &[(String, String)],
    edit: Option<&wire::BoardEdit>,
) -> Result<Scope, crate::api::protobuf::ApiError> {
    let Some(name) = cap.principal() else {
        return Ok(None);
    };
    let denied = || err(StatusCode::FORBIDDEN, "board permission denied");
    let agent = app.sessions.session_cfg(name).await.ok_or_else(denied)?;
    let project = projects
        .iter()
        .find(|(_, name)| *name == agent.project)
        .map(|(id, _)| id.clone());
    let permissions = app.sessions.config().await.acting_permissions(&agent);
    if (edit.is_some_and(|e| Action::parse(&e.action).is_ok_and(Action::host_only))
        && !app.sessions.administers(cap).await)
        || !cap.is_valid()
        || permissions.board_access < required_access(edit)
        || edit.is_some_and(|e| !permissions.sees_board(&e.board, project.as_deref()))
    {
        return Err(denied());
    }
    Ok(Some((permissions, project)))
}

/// Picture bytes for a card the caller can read. Hidden boards answer as missing.
pub(crate) async fn get_attachment(
    State(app): State<App>,
    Extension(cap): Extension<Cap>,
    Path(id): Path<String>,
) -> ApiResult<wire::BoardAttachmentData> {
    app.sessions
        .clone()
        .owned_session_read_operation(async move {
            let projects =
                crate::application::boards::identities(&*app.config_authority.read_config().await);
            let scope = agent_scope(&app, &cap, &projects, None).await?;
            let missing = || err(StatusCode::NOT_FOUND, "attachment not found");
            let (board, data) = app
                .services
                .boards
                .attachment(projects, id)
                .await
                .map_err(|e| err(StatusCode::CONFLICT, e))?
                .ok_or_else(missing)?;
            if scope.is_some_and(|(permissions, project)| {
                !permissions.sees_board(&board, project.as_deref())
            }) {
                return Err(missing());
            }
            Ok(Proto(data))
        })
        .await
}

fn required_access(edit: Option<&wire::BoardEdit>) -> BoardAccess {
    match edit {
        None => BoardAccess::Read,
        // The store refuses an unknown action; until then it needs the most access.
        Some(edit) => Action::parse(&edit.action).map_or(BoardAccess::Admin, Action::access),
    }
}

#[cfg(test)]
#[path = "boards_tests.rs"]
mod tests;
