use crate::api::protobuf::Proto;
use crate::shared::wire;
use axum::http::StatusCode;

use crate::credentials::Cap;

use super::{ApiResult, App, err};

mod settings;
pub(crate) use settings::*;

mod actions;
mod config;
#[cfg(test)]
pub(crate) use config::config_patch;
mod boards;
mod briefing;
mod client_preferences;
mod files;
mod flow_runs;
mod flows;
mod host_avatar;
mod jukebox;
mod library;
mod presets;
pub(crate) use boards::*;
mod profiles;
mod sessions;
mod system;
mod tasks;
mod templates;
mod web_sessions;

pub(crate) use actions::*;
pub(crate) use briefing::*;
pub(crate) use client_preferences::*;
pub(crate) use config::*;
pub(crate) use files::*;
pub(crate) use flows::*;
pub(crate) use host_avatar::*;
pub(crate) use jukebox::*;
pub(crate) use library::*;
pub(crate) use presets::*;
pub(crate) use profiles::*;
pub(crate) use sessions::*;
pub(crate) use system::*;
pub(crate) use tasks::*;
pub(crate) use templates::*;
pub(crate) use web_sessions::*;
/// Lifecycle and edit failures reply 400 even when the cause is internal (io, tmux, git), so the
/// full chain is also logged: an operation the user started over the API must leave its reason
/// in the journal.
fn ack_result(r: anyhow::Result<()>) -> ApiResult {
    r.map_err(|e| {
        tracing::info!("API request failed: {e:#}");
        err(StatusCode::BAD_REQUEST, e)
    })?;
    Ok(Proto(wire::Ack { ok: true }))
}

/// Return 403 for denied or unknown names without revealing session existence.
pub(super) async fn guard(
    m: &App,
    cap: &Cap,
    name: &str,
) -> Result<(), crate::api::protobuf::ApiError> {
    if m.sessions.cap_ok(cap, name).await {
        Ok(())
    } else {
        Err(err(StatusCode::FORBIDDEN, format!("not allowed: {name}")))
    }
}

/// Refuse `what` to a caller without administrative authority
/// ([`administers`](crate::session::SessionRuntime::administers)).
pub(super) async fn guard_admin(
    m: &App,
    cap: &Cap,
    what: &str,
) -> Result<(), crate::api::protobuf::ApiError> {
    if m.sessions.administers(cap).await {
        Ok(())
    } else {
        Err(err(
            StatusCode::FORBIDDEN,
            format!("Only the root token or an agent with SlopWorld control can {what}."),
        ))
    }
}

#[cfg(test)]
mod tests;

mod worktrees;
pub(crate) use worktrees::*;

mod checks;
pub(crate) use checks::*;
