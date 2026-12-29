//! App profiles: list, create (empty or imported from this computer), re-import and delete.

use crate::api::protobuf::{Proto, Readmitted, reply};
use crate::shared::wire;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde_json::json;

use super::{ApiResult, App, err};

async fn blocking<T: Send + 'static>(
    run: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> Result<T, crate::api::protobuf::ApiError> {
    tokio::task::spawn_blocking(run)
        .await
        .map_err(|error| err(StatusCode::INTERNAL_SERVER_ERROR, error))?
        .map_err(|error| err(StatusCode::BAD_REQUEST, error))
}

/// Agents of `app` on profile `name` running now, temporary workers and errands included.
async fn running(m: &App, app: &str, name: &str) -> Vec<String> {
    let cfg = m.sessions.config().await;
    let table = crate::presets::table();
    let users = crate::profiles::users(&cfg, &m.sessions.agent_owners().await, &table);
    m.sessions
        .views()
        .await
        .into_iter()
        .filter(|view| view.runtime.alive)
        .filter(|view| {
            users
                .iter()
                .any(|(a, p, agent)| *a == app && p == name && *agent == view.name)
        })
        .map(|view| view.name)
        .collect()
}

pub(crate) async fn profiles(State(m): State<App>) -> ApiResult<wire::ProfilesReply> {
    let cfg = m.sessions.config().await;
    let table = crate::presets::table();
    let users = crate::profiles::users(&cfg, &m.sessions.agent_owners().await, &table);
    let alive: Vec<String> = m
        .sessions
        .views()
        .await
        .into_iter()
        .filter(|view| view.runtime.alive)
        .map(|view| view.name)
        .collect();
    let listed = blocking({
        let table = table.clone();
        move || Ok(crate::profiles::list(&table))
    })
    .await?;
    let profiles: Vec<serde_json::Value> = listed
        .iter()
        .map(|profile| {
            let used_by: Vec<&String> = users
                .iter()
                .filter(|(app, name, _)| *app == profile.app && *name == profile.name)
                .map(|(_, _, agent)| agent)
                .collect();
            let running: Vec<&&String> = used_by
                .iter()
                .filter(|agent| alive.contains(agent))
                .collect();
            json!({
                "app": profile.app,
                "name": profile.name,
                "path": profile.path,
                "logged_in": profile.logged_in,
                "modified": profile.modified,
                "used_by": used_by,
                "running": running,
            })
        })
        .collect();
    reply(json!({
        "dir": crate::profiles::root(),
        "default_name": crate::profiles::DEFAULT,
        "apps": crate::profiles::apps(&table),
        "profiles": profiles,
    }))
}

pub(crate) async fn create_profile(
    State(_m): State<App>,
    Readmitted(body): Readmitted<wire::CreateProfileReq>,
) -> ApiResult<wire::Ack> {
    let table = crate::presets::table();
    blocking(move || crate::profiles::create(&table, &body.app, body.name.trim(), body.from_host))
        .await?;
    Ok(Proto(wire::Ack { ok: true }))
}

pub(crate) async fn import_profile(
    State(_m): State<App>,
    Path((app, name)): Path<(String, String)>,
) -> ApiResult<wire::Ack> {
    let table = crate::presets::table();
    blocking(move || crate::profiles::import(&table, &app, &name)).await?;
    Ok(Proto(wire::Ack { ok: true }))
}

pub(crate) async fn delete_profile(
    State(m): State<App>,
    Path((app, name)): Path<(String, String)>,
) -> ApiResult<wire::Ack> {
    // Agent start holds the session boundary while it mounts the profile, so checking and
    // detaching under it means no agent starts on the profile in between. The tree (which
    // can be large) is removed after the boundary is released.
    let sessions = m.sessions.clone();
    let detached = sessions
        .owned_session_operation(async move {
            let running = running(&m, &app, &name).await;
            if !running.is_empty() {
                return Err(err(
                    StatusCode::CONFLICT,
                    format!(
                        "Stop {} first: running on this profile.",
                        running.join(", ")
                    ),
                ));
            }
            blocking(move || crate::profiles::detach(&app, &name)).await
        })
        .await?;
    // A dropped request does not cancel the blocking removal.
    blocking(move || {
        #[cfg(test)]
        tests::pause_removal();
        detached.remove()
    })
    .await?;
    Ok(Proto(wire::Ack { ok: true }))
}

#[cfg(test)]
#[path = "profiles_tests.rs"]
mod tests;
