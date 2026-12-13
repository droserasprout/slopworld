pub(crate) mod browser_auth;
mod client_message;
mod compression;
mod events;
mod handlers;
pub(crate) mod protobuf;
mod radio;
mod router;
mod types;
pub(crate) mod web_bundle;
mod ws;

pub(crate) use crate::shared::protocol::TOKEN_HEADER;
pub(crate) use router::router;

use crate::shared::wire;
use axum::http::{HeaderMap, StatusCode};
use protobuf::{ApiError, Proto};
#[cfg(test)]
use serde_json::json;

/// Root authorization captured before HTTP credential resolution.
#[derive(Clone, Copy)]
pub(crate) struct RootGeneration(pub(crate) u64);

pub(super) use crate::application::Application as App;
pub(super) type ApiResult<T = wire::Ack> = Result<Proto<T>, ApiError>;

/// Build the wire error envelope. The alternate form renders an `anyhow::Error` with its whole
/// context chain (`label: cause: root cause`), so the reply names the reason and not only the
/// step that failed; other `Display` types ignore the flag. Server errors are logged here because
/// no other layer logs API failures.
pub(super) fn err(code: StatusCode, e: impl std::fmt::Display) -> ApiError {
    let error = format!("{e:#}");
    if code.is_server_error() {
        tracing::warn!("API reply {code}: {error}");
    }
    (code, Proto(wire::Error { error }))
}

/// Read the request token, if present. `SessionRuntime::resolve_cap` checks it against root credentials and live grants.
/// The `/ws` upgrade also uses this helper because the client sends the header only with the upgrade request.
pub(crate) fn presented_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get(TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

#[cfg(test)]
#[path = "request_tests.rs"]
mod request_tests;

#[cfg(test)]
mod operation_tests;

#[cfg(test)]
mod storage_tests;

#[cfg(test)]
mod save_tests;
