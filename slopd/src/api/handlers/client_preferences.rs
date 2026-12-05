//! Protobuf admission and error mapping for the client preference store.

use axum::extract::{Path, State};
use axum::http::StatusCode;

use super::super::{ApiError, ApiResult, App, Proto, err};
use crate::application::client_preferences::SaveError;
use crate::shared::wire;

pub(crate) async fn get_client_preferences(
    State(app): State<App>,
    Path(device): Path<String>,
) -> ApiResult<wire::ClientPreferences> {
    let result = tokio::task::spawn_blocking(move || app.services.client_preferences.get(&device))
        .await
        .map_err(internal_error)?;
    result.map(Proto).map_err(map_error)
}

pub(crate) async fn put_client_preferences(
    State(app): State<App>,
    Path(device): Path<String>,
    Proto(update): Proto<wire::ClientPreferencesUpdate>,
) -> ApiResult<wire::ClientPreferences> {
    // The blocking worker either publishes the accepted record or keeps the previous revision,
    // including when the requesting client disconnects during the disk write.
    let services = app.services;
    let result = app
        .sessions
        .owned_session_operation(async move {
            tokio::task::spawn_blocking(move || services.client_preferences.save(&device, &update))
                .await
                .map_err(internal_error)
        })
        .await?;
    result.map(Proto).map_err(map_error)
}

fn map_error(error: SaveError) -> ApiError {
    match error {
        SaveError::Invalid => err(StatusCode::BAD_REQUEST, "invalid client preferences"),
        SaveError::Conflict => err(StatusCode::CONFLICT, "client preferences changed"),
        SaveError::Storage(error) => internal_error(error),
    }
}

fn internal_error(error: impl std::fmt::Display) -> ApiError {
    tracing::error!("client preferences: {error}");
    err(
        StatusCode::INTERNAL_SERVER_ERROR,
        "client preferences unavailable",
    )
}

pub(crate) async fn import_client_preferences(
    State(app): State<App>,
    Proto(request): Proto<wire::ClientPreferencesImport>,
) -> ApiResult<wire::Ack> {
    use crate::application::client_preferences::{ImportError, ProjectIds};

    // Read the project names inside the operation so a concurrent rename cannot
    // slip between the lookup and the commit.
    let services = app.services.clone();
    let projects = crate::application::projects::Projects::new(&app);
    let result = app
        .sessions
        .owned_session_operation(async move {
            let ids: ProjectIds = projects
                .projects()
                .await
                .into_iter()
                .filter(|project| !project.config.id.is_empty())
                .map(|project| (project.config.name, project.config.id))
                .collect();
            tokio::task::spawn_blocking(move || {
                services
                    .client_preferences
                    .import(request.profile_text.as_deref(), &ids)
            })
            .await
            .map_err(internal_error)
        })
        .await?;
    result.map(Proto).map_err(|error| match error {
        ImportError::Missing => err(
            StatusCode::NOT_FOUND,
            "No SlopWorld profile settings file was found",
        ),
        ImportError::Invalid => err(
            StatusCode::BAD_REQUEST,
            "No supported settings were found in this file",
        ),
        ImportError::Save(error) => map_error(error),
    })
}
