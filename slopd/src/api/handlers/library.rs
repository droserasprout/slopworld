use crate::api::protobuf::{OptionalProto, Proto, domain, reply};
use crate::application::launch::Launches;
use crate::application::library::Library;
use crate::application::projects::Projects;
use crate::shared::wire;
use axum::extract::{Path, Query, State};

use serde_json::json;

use crate::config::LibraryItemCfg;
use crate::session::RunWhere;

use super::super::types::*;
use super::{ApiResult, App, err};

#[derive(Default, serde::Deserialize)]
pub(crate) struct ProjectsQuery {
    /// Also inspect every project's checkouts, as the `projects` push carries them.
    #[serde(default)]
    checkouts: bool,
}

pub(crate) async fn list_projects(
    State(m): State<App>,
    Query(q): Query<ProjectsQuery>,
) -> ApiResult<wire::ProjectsReply> {
    let catalog = if q.checkouts {
        crate::application::projects::catalog(&m).await
    } else {
        crate::application::projects::Catalog {
            projects: Projects::new(&m).projects().await,
            checkouts: Vec::new(),
            revision: 0,
        }
    };
    crate::api::events::projects_reply(&catalog.projects, &catalog.checkouts, catalog.revision)
        .map(Proto)
        .map_err(|e| err(axum::http::StatusCode::INTERNAL_SERVER_ERROR, e))
}

pub(crate) async fn one_project(
    State(m): State<App>,
    Path(name): Path<String>,
) -> ApiResult<wire::Project> {
    Projects::new(&m)
        .projects()
        .await
        .into_iter()
        .find(|p| p.config.name == name)
        .map(|p| reply(json!(p)))
        .ok_or_else(|| {
            err(
                axum::http::StatusCode::NOT_FOUND,
                format!("Project {name:?} does not exist."),
            )
        })?
}

pub(crate) async fn create_project(
    State(m): State<App>,
    Proto(value): Proto<wire::Project>,
) -> ApiResult<wire::Ack> {
    let p = domain::<crate::config::ProjectCfg>(value)?;
    super::ack_result(Projects::new(&m).add_project(p).await)
}

pub(crate) async fn project_preview(
    Proto(req): Proto<wire::ProjectPreviewReq>,
) -> ApiResult<wire::ProjectPreviewResult> {
    let req: ProjectPreviewReq = domain(req)?;
    reply(json!({
        "name": req.name,
        "temp": req.temp,
        "dir": if req.temp { crate::paths::temp_dir(&req.name) } else { String::new() },
    }))
}

pub(crate) async fn update_project(
    State(m): State<App>,
    Path(name): Path<String>,
    Proto(value): Proto<wire::Project>,
) -> ApiResult<wire::Ack> {
    let p = domain::<crate::config::ProjectCfg>(value)?;
    super::ack_result(Projects::new(&m).update_project(&name, p).await)
}

pub(crate) async fn destroy_project(
    State(m): State<App>,
    Path(name): Path<String>,
) -> ApiResult<wire::Ack> {
    super::ack_result(Projects::new(&m).remove_project(&name).await)
}

pub(crate) async fn list_library(State(m): State<App>) -> ApiResult<wire::LibraryReply> {
    reply(json!({ "library": Library::new(&m).library().await }))
}

pub(crate) async fn create_library_item(
    State(m): State<App>,
    Proto(sc): Proto<wire::LibraryItem>,
) -> ApiResult<wire::Ack> {
    let sc: LibraryItemCfg = domain(sc)?;
    super::ack_result(Library::new(&m).add_library_item(sc).await)
}

pub(crate) async fn update_library_item(
    State(m): State<App>,
    Path(name): Path<String>,
    Proto(sc): Proto<wire::LibraryItem>,
) -> ApiResult<wire::Ack> {
    let sc: LibraryItemCfg = domain(sc)?;
    super::ack_result(Library::new(&m).update_library_item(&name, sc).await)
}

pub(crate) async fn destroy_library_item(
    State(m): State<App>,
    Path(name): Path<String>,
) -> ApiResult<wire::Ack> {
    super::ack_result(Library::new(&m).remove_library_item(&name).await)
}

/// Return the temporary agent's name after startup, before delayed text delivery.
/// This prevents the client from waiting for the text and reaching its timeout.
/// The body selects the destination with `{"project":"..."}` or `{"temp":true}`.
/// An empty body is allowed when the errand specifies its destination.
pub(crate) async fn run_library_item(
    State(m): State<App>,
    Path(name): Path<String>,
    OptionalProto(want): OptionalProto<wire::RunWhere>,
) -> ApiResult<wire::SessionResult> {
    let session = Launches::new(&m)
        .run_library_item(
            &name,
            want.map(domain::<RunWhere>)
                .transpose()?
                .unwrap_or_default(),
        )
        .await
        .map_err(|e| err(axum::http::StatusCode::BAD_REQUEST, e))?;
    reply(json!({ "ok": true, "session": session }))
}

#[cfg(test)]
#[path = "library_tests.rs"]
mod tests;

pub(crate) async fn preview_timer(
    State(m): State<App>,
    Proto(value): Proto<wire::TimerConfig>,
) -> ApiResult<wire::TimerPreview> {
    let timer: crate::config::TimerCfg = domain(value)?;
    let next = Library::preview_timer(&m, &timer)
        .map_err(|error| err(axum::http::StatusCode::BAD_REQUEST, error))?;
    reply(json!({ "next_at": next }))
}

pub(crate) async fn run_timer(
    State(m): State<App>,
    Path(name): Path<String>,
) -> ApiResult<wire::Ack> {
    super::ack_result(Library::run_timer(&m, name).await)
}
