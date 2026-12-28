//! Runtime catalog, host readiness and usage HTTP boundaries.
use crate::api::protobuf::reply;
use crate::shared::wire;

use axum::extract::State;

use serde_json::json;

use super::super::{ApiResult, App};

pub(crate) async fn usage(State(m): State<App>) -> ApiResult<wire::UsageSnapshot> {
    reply(json!(m.services.usage().await))
}

/// Host readiness checks from the daemon's own environment. Each probe is time-boxed, so
/// the reply is bounded; it reads accepted state and holds no session boundary.
pub(crate) async fn doctor(State(m): State<App>) -> ApiResult<wire::DoctorReport> {
    let cfg = m.sessions.config().await;
    let templates = m.services.templates.list().await;
    let table = crate::presets::table();
    reply(json!(
        Box::pin(crate::doctor::run(cfg, templates, table)).await
    ))
}

pub(crate) async fn audio(State(m): State<App>) -> ApiResult<wire::AudioState> {
    reply(json!(m.services.music.state().await))
}

/// Supply the station catalog for jukebox clients. Keep URLs in the daemon.
/// Return only IDs, stream keys, rates, and display metadata.
pub(crate) async fn jukebox() -> ApiResult<wire::JukeboxCatalog> {
    reply(json!(crate::jukebox::catalog()))
}

/// Open the Spotify terminal owned by the daemon. Playback uses the ordinary audio selection.
pub(crate) async fn ncspot(
    State(m): State<App>,
    super::super::protobuf::Proto(q): super::super::protobuf::Proto<wire::RedrawReq>,
) -> ApiResult<wire::SessionResult> {
    let session = m
        .services
        .music
        .open_spotify(
            &crate::application::MusicOperations::new(&m),
            q.cols
                .map(|n| u16::try_from(n.clamp(1, u32::from(u16::MAX))).unwrap_or(u16::MAX)),
            q.rows
                .map(|n| u16::try_from(n.clamp(1, u32::from(u16::MAX))).unwrap_or(u16::MAX)),
        )
        .await
        .map_err(|e| super::super::err(axum::http::StatusCode::INTERNAL_SERVER_ERROR, e))?;
    reply(json!({"ok": true, "session": session}))
}

/// Start or adopt the librespot device. Its terminal shows the one-time sign-in.
pub(crate) async fn librespot(
    State(m): State<App>,
    super::super::protobuf::Proto(q): super::super::protobuf::Proto<wire::RedrawReq>,
) -> ApiResult<wire::LibrespotResult> {
    let size = |n: Option<u32>| {
        n.map(|n| u16::try_from(n.clamp(1, u32::from(u16::MAX))).unwrap_or(u16::MAX))
    };
    let opened = m
        .services
        .music
        .open_librespot(
            &crate::application::MusicOperations::new(&m),
            size(q.cols),
            size(q.rows),
        )
        .await
        .map_err(|e| super::super::err(axum::http::StatusCode::INTERNAL_SERVER_ERROR, e))?;
    reply(json!({"ok": true, "session": opened.session, "sign_in": opened.sign_in}))
}

#[cfg(test)]
#[path = "system_tests.rs"]
mod tests;
