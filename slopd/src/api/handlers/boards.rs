//! Shared, authenticated board operations. The session read lease stabilizes the
//! project catalog through commit even when the caller disconnects.
use super::{ApiResult, App, Cap, Proto, err, wire};
use crate::config::AgentPermissions;
use axum::{
    Extension,
    extract::{Path, Query, State},
    http::StatusCode,
};

/// An agent's board permissions and its own project; `None` for the host.
type Scope = Option<(AgentPermissions, Option<String>)>;

#[derive(serde::Deserialize)]
pub(crate) struct BoardFilter {
    pub(crate) task: Option<String>,
    /// A revision from an earlier read; an equal current one answers `unchanged`.
    pub(crate) since: Option<String>,
    /// Include archived cards, under each column's `archived_cards`.
    #[serde(default)]
    pub(crate) archived: bool,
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
    access(app, cap, Request::Edit(edit)).await
}

enum Request {
    Read(BoardFilter),
    Edit(wire::BoardEdit),
}

async fn access(app: App, cap: Cap, request: Request) -> ApiResult<wire::BoardCatalog> {
    app.sessions
        .clone()
        .owned_session_read_operation(async move {
            let projects =
                crate::application::boards::identities(&*app.config_authority.read_config().await);
            let edit = match &request {
                Request::Edit(edit) => Some(edit),
                Request::Read(_) => None,
            };
            let scope = agent_scope(&app, &cap, &projects, edit).await?;
            let boards = &app.services.boards;
            let mut catalog = match request {
                // A scoped view also depends on the agent's permissions, which the
                // store revision does not cover, so it is never conditional.
                Request::Read(filter) => {
                    let known = filter.since.filter(|_| scope.is_none());
                    boards
                        .read(projects, filter.task, filter.archived, known)
                        .await
                }
                Request::Edit(edit) => {
                    let author = cap.principal().unwrap_or("host").to_owned();
                    boards.run(projects, Some((edit, author))).await
                }
            }
            .map_err(|e| err(StatusCode::CONFLICT, format!("{e:#}")))?;
            let level = scope
                .as_ref()
                .map_or(crate::config::BoardAccess::Admin, |(p, _)| p.board_access);
            catalog.can_write = level >= crate::config::BoardAccess::Write;
            catalog.can_admin = level == crate::config::BoardAccess::Admin;
            if let Some((permissions, project)) = scope {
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
    let permissions = agent.permissions;
    if edit.is_some_and(|e| matches!(e.action.as_str(), "enable-board" | "disable-board"))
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
                .map_err(|e| err(StatusCode::CONFLICT, format!("{e:#}")))?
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

fn required_access(edit: Option<&wire::BoardEdit>) -> crate::config::BoardAccess {
    use crate::config::BoardAccess;
    match edit.map(|e| e.action.as_str()) {
        None => BoardAccess::Read,
        Some(
            "add-column" | "rename-column" | "move-column" | "add-card" | "move-card" | "title"
            | "describe" | "assign" | "comment" | "link" | "unlink" | "priority" | "label"
            | "unlabel" | "add-check" | "check" | "uncheck" | "edit-check" | "remove-check"
            | "attach" | "detach" | "archive-card" | "restore-card" | "archive-column",
        ) => BoardAccess::Write,
        Some(_) => BoardAccess::Admin,
    }
}

#[cfg(test)]
#[path = "boards_tests.rs"]
mod tests;
