//! Root routes that mint browser pairing codes and list or revoke browser sessions.
//! A paired browser is root-equivalent and may list and revoke; only the root bearer
//! mints codes, so a browser session cannot enrol further browsers.
//! Cookie admission and the pairing page belong to `api/browser_auth.rs`.
//! These routes skip the session boundary; store calls run on the blocking pool
//! because a change saves the sessions file with a synced write.

use axum::Extension;
use axum::extract::{Path, State};
use axum::http::StatusCode;

use super::super::{ApiError, ApiResult, App, Proto, RootGeneration, err};
use crate::application::browser_sessions::{Revocation, off_runtime};
use crate::credentials::Cap;
use crate::shared::wire;

pub(crate) async fn mint_browser_pairing(
    State(app): State<App>,
    Extension(cap): Extension<Cap>,
    Extension(RootGeneration(generation)): Extension<RootGeneration>,
) -> ApiResult<wire::BrowserPairing> {
    require_bearer(&cap)?;
    let code = off_runtime(&app.services, move |sessions| sessions.mint(generation))
        .await
        .flatten()
        .ok_or_else(|| err(StatusCode::SERVICE_UNAVAILABLE, "pairing codes unavailable"))?;
    Ok(Proto(wire::BrowserPairing {
        code,
        url: crate::api::browser_auth::public_url().map(String::from),
    }))
}

pub(crate) async fn list_browser_sessions(
    State(app): State<App>,
    Extension(cap): Extension<Cap>,
    Extension(RootGeneration(generation)): Extension<RootGeneration>,
) -> ApiResult<wire::BrowserSessions> {
    let mut sessions = off_runtime(&app.services, move |sessions| sessions.list(generation))
        .await
        .flatten()
        .ok_or_else(|| {
            err(
                StatusCode::SERVICE_UNAVAILABLE,
                "browser sessions unavailable",
            )
        })?;
    if let Cap::Browser(lease) = &cap {
        for session in &mut sessions {
            session.current = session.id == lease.session_id();
        }
    }
    Ok(Proto(wire::BrowserSessions { sessions }))
}

pub(crate) async fn revoke_browser_session(
    State(app): State<App>,
    Extension(RootGeneration(generation)): Extension<RootGeneration>,
    Path(id): Path<String>,
) -> ApiResult {
    let revocation = off_runtime(&app.services, move |sessions| {
        sessions.revoke(generation, &id)
    })
    .await
    .ok_or_else(|| {
        err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "browser session revocation failed",
        )
    })?;
    match revocation {
        Revocation::Revoked => Ok(Proto(wire::Ack { ok: true })),
        Revocation::Missing => Err(err(StatusCode::NOT_FOUND, "browser session not found")),
        Revocation::Unsaved => Err(err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "browser session revoked until the daemon restarts: the sessions file could not be saved; rotate the root token to revoke it for good",
        )),
    }
}

fn require_bearer(cap: &Cap) -> Result<(), ApiError> {
    if !matches!(cap, Cap::Root) {
        return Err(err(StatusCode::FORBIDDEN, "root bearer required"));
    }
    Ok(())
}
