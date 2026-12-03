//! Root-bearer routes that mint browser pairing codes and list or revoke browser
//! sessions. Cookie admission and the pairing page belong to `api/browser_auth.rs`.

use axum::Extension;
use axum::extract::{Path, State};
use axum::http::StatusCode;

use super::super::{ApiError, ApiResult, App, Proto, RootGeneration, err};
use crate::credentials::Cap;
use crate::shared::wire;

pub(crate) async fn mint_browser_pairing(
    State(app): State<App>,
    Extension(cap): Extension<Cap>,
    Extension(RootGeneration(generation)): Extension<RootGeneration>,
) -> ApiResult<wire::BrowserPairing> {
    require_bearer(&cap)?;
    let code = app
        .services
        .browser_sessions
        .mint(generation)
        .ok_or_else(|| err(StatusCode::SERVICE_UNAVAILABLE, "pairing codes unavailable"))?;
    Ok(Proto(wire::BrowserPairing {
        code,
        origin: crate::api::browser_auth::configured_origin()
            .map(|url| url.origin().ascii_serialization()),
    }))
}

pub(crate) async fn list_browser_sessions(
    State(app): State<App>,
    Extension(cap): Extension<Cap>,
    Extension(RootGeneration(generation)): Extension<RootGeneration>,
) -> ApiResult<wire::BrowserSessions> {
    require_bearer(&cap)?;
    let sessions = app
        .services
        .browser_sessions
        .list(generation)
        .ok_or_else(|| {
            err(
                StatusCode::SERVICE_UNAVAILABLE,
                "browser sessions unavailable",
            )
        })?;
    Ok(Proto(wire::BrowserSessions { sessions }))
}

pub(crate) async fn revoke_browser_session(
    State(app): State<App>,
    Extension(cap): Extension<Cap>,
    Extension(RootGeneration(generation)): Extension<RootGeneration>,
    Path(id): Path<String>,
) -> ApiResult {
    require_bearer(&cap)?;
    if !app.services.browser_sessions.revoke(generation, &id) {
        return Err(err(StatusCode::NOT_FOUND, "browser session not found"));
    }
    Ok(Proto(wire::Ack { ok: true }))
}

fn require_bearer(cap: &Cap) -> Result<(), ApiError> {
    if !matches!(cap, Cap::Root) {
        return Err(err(StatusCode::FORBIDDEN, "root bearer required"));
    }
    Ok(())
}
