//! The rules `slopctl prime` prints for its caller (`application/briefing.rs` chooses them).
use super::{ApiResult, App, Proto, err, wire};
use crate::application::briefing::{Reader, briefing};
use crate::credentials::Cap;
use axum::{Extension, extract::State, http::HeaderMap, http::StatusCode};

/// A scoped token reads its own briefing, whatever session the request names.
pub(crate) async fn get_briefing(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
) -> ApiResult<wire::BriefingReply> {
    let caller = super::task_principal(&cap, &headers)?;
    let config = m.config_authority.snapshot().await;
    let settings = &config.daemon.instructions;
    if caller == crate::tasks::HOST || m.sessions.is_host(&caller).await {
        return Ok(Proto(briefing(settings, &Reader::Host)));
    }
    let agent = m.sessions.session_cfg(&caller).await.ok_or_else(|| {
        err(
            StatusCode::BAD_REQUEST,
            format!("Session {caller} does not exist."),
        )
    })?;
    let reader = Reader::Agent {
        worker: agent.worker,
        permissions: &agent.permissions,
        workers: &agent.workers,
        project: config.project(&agent.project),
    };
    Ok(Proto(briefing(settings, &reader)))
}

#[cfg(test)]
#[path = "briefing_tests.rs"]
mod tests;
