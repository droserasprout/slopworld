//! Check run HTTP authorization and wire projection. Starting needs worktree management that
//! reaches the project, and a worker may check only the worktree it is attached to; every
//! agent reads its own project's runs. `application/checks.rs` owns the runs.
use super::{ApiResult, App, err};
use crate::api::protobuf::{Proto, domain};
use crate::application::checks::{Checks, StartRequest};
use crate::application::workers::Workers;
use crate::checks::{CheckRun, Trigger};
use crate::config::ProjectScope;
use crate::credentials::Cap;
use crate::shared::wire;
use axum::{
    Extension,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
};
use serde::Deserialize;

#[derive(Deserialize)]
pub(crate) struct ChecksQuery {
    #[serde(default)]
    project: String,
    #[serde(default)]
    worktree: String,
}

pub(crate) async fn list_checks(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Query(q): Query<ChecksQuery>,
) -> ApiResult<wire::CheckRuns> {
    let caller = principal(&cap, &headers)?;
    let project = Workers::new(&m)
        .project_in_scope(&caller, &q.project, read_scope(&m, &cap).await)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    let runs = Checks::new(&m)
        .list(&project, &q.worktree)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(Proto(wire::CheckRuns {
        runs: wire_runs(runs)?,
    }))
}

/// Returns once the runs are queued; `GET /api/checks` reports how they end.
pub(crate) async fn start_checks(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    generation: Option<Extension<crate::api::RootGeneration>>,
    headers: HeaderMap,
    Proto(q): Proto<wire::StartChecksReq>,
) -> ApiResult<wire::StartChecksReply> {
    let generation = generation.map(|g| g.0.0);
    let caller = principal(&cap, &headers)?;
    let (project, own, actor) = crate::application::Configuration::new(&m)
        .session_read_request(async {
            if !m.config_authority.still_admits(&cap, generation) {
                return Err(err(StatusCode::UNAUTHORIZED, "capability revoked"));
            }
            let scope = m.sessions.worktree_scope(&cap).await;
            if !scope.allowed() {
                return Err(err(
                    StatusCode::FORBIDDEN,
                    "Running checks needs worktree management.",
                ));
            }
            let project = Workers::new(&m)
                .project_in_scope(&caller, &q.project, scope)
                .await
                .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
            let own = match cap.principal() {
                Some(name) => m.sessions.session_cfg(name).await,
                None => None,
            };
            let actor = crate::application::flow_events::admitted(&m.sessions, &cap, &caller).await;
            Ok((project, own, actor))
        })
        .await?;
    // An agent's own worktree is the default; a worker gets no other.
    let worktree = match (&own, q.worktree.is_empty()) {
        (Some(session), true) => session.worktree.clone(),
        _ => q.worktree.clone(),
    };
    let only_worktree = own
        .as_ref()
        .filter(|session| session.worker)
        .map(|session| session.worktree.clone());
    let started = Checks::new(&m)
        .start(StartRequest {
            project,
            worktree,
            check: q.check,
            trigger: Trigger::Manual,
            only_worktree,
            actor,
        })
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(Proto(wire::StartChecksReply {
        runs: wire_runs(started.runs)?,
        not_needed: started.not_needed,
    }))
}

pub(crate) async fn check_log(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<wire::CheckLog> {
    let caller = principal(&cap, &headers)?;
    let checks = Checks::new(&m);
    let not_found = || err(StatusCode::NOT_FOUND, format!("no check run {id}"));
    let run = checks.get(&id).await.ok_or_else(not_found)?;
    // The run's project must be one the caller may read.
    let name = m
        .config_authority
        .read_config()
        .await
        .projects
        .iter()
        .find(|project| project.id == run.project_id)
        .map(|project| project.name.clone())
        .ok_or_else(not_found)?;
    Workers::new(&m)
        .project_in_scope(&caller, &name, read_scope(&m, &cap).await)
        .await
        .map_err(|_denied| not_found())?;
    let (text, truncated) = checks
        .log(&id)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(Proto(wire::CheckLog { text, truncated }))
}

fn wire_runs(runs: Vec<CheckRun>) -> Result<Vec<wire::CheckRun>, crate::api::protobuf::ApiError> {
    runs.into_iter().map(domain).collect()
}

/// Every agent reads its own project's checks; one that manages every project's worktrees
/// reads those too.
async fn read_scope(m: &App, cap: &Cap) -> ProjectScope {
    m.sessions
        .worktree_scope(cap)
        .await
        .max(ProjectScope::Project)
}

/// Root requests act as the host; scoped ones as the grantor, within its permissions.
fn principal(cap: &Cap, headers: &HeaderMap) -> Result<String, crate::api::protobuf::ApiError> {
    match cap {
        Cap::Root | Cap::Browser(_) => Ok(crate::tasks::HOST.into()),
        Cap::Scoped(_) => super::task_principal(cap, headers),
    }
}

#[cfg(test)]
#[path = "checks_tests.rs"]
mod tests;
