//! Worktree HTTP authorization and wire projection; recovery fields stay in durable records.
use super::{ApiResult, App, err};
use crate::api::protobuf::{Proto, domain};
use crate::application::workers::Workers;
use crate::application::worktrees::Worktrees;
use crate::config::ProjectScope;
use crate::credentials::Cap;
use crate::shared::wire;
use crate::worktrees::checkout::RemovalOptions;
use axum::{
    Extension,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
};
use futures::StreamExt;
use serde::Deserialize;

#[derive(Deserialize)]
pub(crate) struct WorktreeQuery {
    #[serde(default)]
    project: String,
}

#[derive(Default, Deserialize)]
pub(crate) struct ListWorktreesQuery {
    #[serde(default)]
    project: String,
    /// Also read each checkout's uncommitted files and distance from the main branch, which
    /// costs a Git status apiece.
    #[serde(default)]
    changes: bool,
}

/// Checkouts whose changes are read at once; each runs several short Git children.
const CHANGES_CONCURRENCY: usize = 4;

/// Removal options are query flags, so a bodiless `DELETE` keeps its earlier meaning.
#[derive(Deserialize)]
pub(crate) struct RemoveWorktreeQuery {
    #[serde(default)]
    project: String,
    #[serde(default)]
    delete_files: bool,
    #[serde(default)]
    delete_branch: bool,
    #[serde(default)]
    force: bool,
}

pub(crate) async fn list_worktrees(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Query(q): Query<ListWorktreesQuery>,
) -> ApiResult<wire::WorktreesReply> {
    let caller = worktree_principal(&cap, &headers)?;
    let project = readable_project(&m, &cap, &caller, &q.project).await?;
    let views = Worktrees::new(&m)
        .worktree_list(&project)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    let worktrees = futures::stream::iter(views)
        .map(|view| async {
            let changes = match q.changes {
                true => worktree_changes(&view.worktree).await,
                false => None,
            };
            wire::Worktree {
                changes,
                ..crate::api::events::worktree_view(view)
            }
        })
        .buffered(CHANGES_CONCURRENCY)
        .collect()
        .await;
    Ok(Proto(wire::WorktreesReply { worktrees }))
}

/// `None` where Git cannot tell, such as a missing checkout. The main one is the project's
/// directory, which may lie inside its repository; any other must be its own checkout.
async fn worktree_changes(w: &crate::worktrees::Worktree) -> Option<wire::WorktreeChanges> {
    if w.id != "main" {
        crate::worktrees::resolution::verify_checkout(w)
            .await
            .ok()?;
    }
    let path = std::path::Path::new(&w.path);
    let status = crate::git::status_with_counts(path, false).await.ok()??;
    Some(wire::WorktreeChanges {
        files: u32::try_from(status.changed).unwrap_or(u32::MAX),
        truncated: status.truncated,
        drift: status.parent.map(|parent| wire::WorktreeDrift {
            parent: parent.name,
            ahead: parent.ahead,
            behind: parent.behind,
        }),
    })
}

/// Admission takes the shared boundary briefly; Git runs with no session boundary held.
pub(crate) async fn create_worktree(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    generation: Option<Extension<crate::api::RootGeneration>>,
    headers: HeaderMap,
    Proto(q): Proto<wire::CreateWorktreeReq>,
) -> ApiResult<wire::Worktree> {
    let generation = generation.map(|g| g.0.0);
    let mut q: crate::application::worktrees::WorktreeRequest = domain(q)?;
    let caller = worktree_principal(&cap, &headers)?;
    (q.project, q.actor) = crate::application::Configuration::new(&m)
        .session_read_request(async {
            if !m.config_authority.still_admits(&cap, generation) {
                return Err(err(StatusCode::UNAUTHORIZED, "capability revoked"));
            }
            let scope = require_manage(&m, &cap).await?;
            if !q.path.is_empty() {
                super::guard_admin(&m, &cap, "register an external checkout").await?;
            }
            let project = Workers::new(&m)
                .project_in_scope(&caller, &q.project, scope)
                .await
                .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
            let actor = crate::application::flow_events::admitted(&m.sessions, &cap, &caller).await;
            Ok((project, actor))
        })
        .await?;
    let admit = manage_admission(&m, &cap, generation, &caller, &q.project);
    let worktree = Box::pin(Worktrees::new(&m).create_admitted_worktree(q, admit))
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(Proto(crate::api::events::worktree_reply(worktree)))
}

/// Like creation: admission takes the shared boundary briefly, the removal claims its
/// record under the exclusive one and deletes the checkout with no boundary held.
pub(crate) async fn remove_worktree(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    generation: Option<Extension<crate::api::RootGeneration>>,
    headers: HeaderMap,
    Path(selector): Path<String>,
    Query(q): Query<RemoveWorktreeQuery>,
) -> ApiResult {
    let generation = generation.map(|g| g.0.0);
    let options = RemovalOptions {
        delete_files: q.delete_files,
        delete_branch: q.delete_branch,
        force: q.force,
    };
    let caller = worktree_principal(&cap, &headers)?;
    let (project, actor) = crate::application::Configuration::new(&m)
        .session_read_request(async {
            if !m.config_authority.still_admits(&cap, generation) {
                return Err(err(StatusCode::UNAUTHORIZED, "capability revoked"));
            }
            let scope = require_manage(&m, &cap).await?;
            // Registering external checkouts is administrative; so is deleting their files,
            // and discarding uncommitted or unmerged work anywhere.
            if q.delete_files || q.force {
                super::guard_admin(
                    &m,
                    &cap,
                    "delete external checkout files or force a removal",
                )
                .await?;
            }
            let project = Workers::new(&m)
                .project_in_scope(&caller, &q.project, scope)
                .await
                .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
            let actor = crate::application::flow_events::admitted(&m.sessions, &cap, &caller).await;
            Ok((project, actor))
        })
        .await?;
    let admit = manage_admission(&m, &cap, generation, &caller, &project);
    super::ack_result(
        Box::pin(
            Worktrees::new(&m).remove_selected_worktree(project, selector, options, actor, admit),
        )
        .await,
    )
}

/// Landing moves the project's base branch: it needs worktree management and the `land`
/// permission (root has both). Overrides are administrative. Admission takes the shared
/// boundary briefly; the land itself holds neither guard across Git.
pub(crate) async fn land_worktree(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    generation: Option<Extension<crate::api::RootGeneration>>,
    headers: HeaderMap,
    Path(selector): Path<String>,
    Proto(q): Proto<wire::LandReq>,
) -> ApiResult<wire::LandReply> {
    use crate::application::landing::{LandOptions, LandRequest, Lander, Landing};
    let generation = generation.map(|g| g.0.0);
    let caller = worktree_principal(&cap, &headers)?;
    let (project, actor) = crate::application::Configuration::new(&m)
        .session_read_request(async {
            if !m.config_authority.still_admits(&cap, generation) {
                return Err(err(StatusCode::UNAUTHORIZED, "capability revoked"));
            }
            let scope = require_manage(&m, &cap).await?;
            let scope = scope.min(m.sessions.land_scope(&cap).await);
            if !scope.allowed() {
                return Err(err(
                    StatusCode::FORBIDDEN,
                    "Landing is denied: it needs the Land permission.",
                ));
            }
            if q.force_checklist || q.force_review || !q.skip_checks_reason.trim().is_empty() {
                super::guard_admin(
                    &m,
                    &cap,
                    "land past an open checklist, a moved review or missing checks",
                )
                .await?;
            }
            let project = Workers::new(&m)
                .project_in_scope(&caller, &q.project, scope)
                .await
                .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
            // The lander's identity as admitted: board edits and the receipt record it.
            let actor = crate::application::flow_events::admitted(&m.sessions, &cap, &caller).await;
            Ok((project, actor))
        })
        .await?;
    let request = LandRequest {
        expected_head: None,
        project,
        selector,
        lander: Lander {
            name: cap.principal().unwrap_or(crate::tasks::HOST).to_owned(),
            root: cap.may_create(),
            overrides: m.sessions.administers(&cap).await,
            cap: cap.clone(),
            actor,
        },
        options: LandOptions {
            dry_run: q.dry_run,
            stop_sessions: q.stop_sessions,
            keep_worktree: q.keep_worktree,
            force_checklist: q.force_checklist,
            force_review: q.force_review,
            skip_checks: !q.skip_checks_reason.trim().is_empty(),
        },
        skip_checks_reason: q.skip_checks_reason.trim().to_owned(),
    };
    let admit = land_admission(&m, &cap, generation, &caller, &request.project);
    let report = Box::pin(Landing::new(&m).land(request, admit))
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(Proto(domain(report)?))
}

pub(crate) async fn rename_worktree(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<WorktreeQuery>,
    Proto(req): Proto<wire::CreateWorktreeReq>,
) -> ApiResult<wire::Worktree> {
    let scope = require_manage(&m, &cap).await?;
    let caller = worktree_principal(&cap, &headers)?;
    let project = Workers::new(&m)
        .project_in_scope(&caller, &q.project, scope)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;

    let req: crate::application::worktrees::WorktreeRequest = domain(req)?;
    let worktree = Worktrees::new(&m)
        .rename_worktree(project, id, req.name)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(Proto(crate::api::events::worktree_reply(worktree)))
}

pub(crate) async fn preview_worktree(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Proto(q): Proto<wire::CreateWorktreeReq>,
) -> ApiResult<wire::WorktreeBase> {
    // Match worker spawn: a blank base follows the selected caller's checkout.
    let caller = super::task_principal(&cap, &headers)?;
    let project = readable_project(&m, &cap, &caller, &q.project).await?;
    let commit = Worktrees::new(&m)
        .worktree_base(&caller, &project, q.base.as_deref().unwrap_or(""))
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(Proto(wire::WorktreeBase { commit }))
}

/// Worktrees belong to projects, so root requests need no agent or worker owner.
/// Scoped requests act as the grantor, within its permissions, regardless of the session header.
fn worktree_principal(
    cap: &Cap,
    headers: &HeaderMap,
) -> Result<String, crate::api::protobuf::ApiError> {
    match cap {
        Cap::Root | Cap::Browser(_) => Ok(crate::tasks::HOST.into()),
        Cap::Scoped(_) => super::task_principal(cap, headers),
    }
}

#[cfg(test)]
#[path = "worktrees_tests.rs"]
mod tests;

/// Rechecked under the session boundary right before a worktree record of `project` changes:
/// the permission may have been taken away, or narrowed to the caller's own project.
fn manage_admission(
    m: &App,
    cap: &Cap,
    generation: Option<u64>,
    caller: &str,
    project: &str,
) -> impl Fn() -> futures::future::BoxFuture<'static, anyhow::Result<()>> + Send + Sync + 'static {
    let (m, cap) = (m.clone(), cap.clone());
    let (caller, project) = (caller.to_owned(), project.to_owned());
    move || {
        let (m, cap) = (m.clone(), cap.clone());
        let (caller, project) = (caller.clone(), project.clone());
        Box::pin(async move {
            let scope = m.sessions.worktree_scope(&cap).await;
            anyhow::ensure!(
                m.config_authority.still_admits(&cap, generation) && scope.allowed(),
                "Worktree management is denied."
            );
            Workers::new(&m)
                .project_in_scope(&caller, &project, scope)
                .await?;
            Ok(())
        })
    }
}

/// [`manage_admission`] with the Land permission: a land may wait for its turn, and what
/// admitted the request may be gone by then.
fn land_admission(
    m: &App,
    cap: &Cap,
    generation: Option<u64>,
    caller: &str,
    project: &str,
) -> impl Fn() -> futures::future::BoxFuture<'static, anyhow::Result<()>> + Send + Sync + 'static {
    let manage = manage_admission(m, cap, generation, caller, project);
    let (m, cap) = (m.clone(), cap.clone());
    let (caller, project) = (caller.to_owned(), project.to_owned());
    move || {
        let (manage, m, cap) = (manage(), m.clone(), cap.clone());
        let (caller, project) = (caller.clone(), project.clone());
        Box::pin(async move {
            manage.await?;
            let scope = m.sessions.land_scope(&cap).await;
            anyhow::ensure!(
                scope.allowed(),
                "Landing is denied: it needs the Land permission."
            );
            Workers::new(&m)
                .project_in_scope(&caller, &project, scope)
                .await?;
            Ok(())
        })
    }
}

/// Whose worktrees the caller may manage; the project it names is then resolved within that.
async fn require_manage(
    m: &App,
    cap: &Cap,
) -> Result<ProjectScope, crate::api::protobuf::ApiError> {
    let scope = m.sessions.worktree_scope(cap).await;
    if scope.allowed() {
        Ok(scope)
    } else {
        Err(err(StatusCode::FORBIDDEN, "Worktree management is denied."))
    }
}

/// Every agent reads its own project's worktrees; one that manages every project's reads those.
async fn readable_project(
    m: &App,
    cap: &Cap,
    caller: &str,
    requested: &str,
) -> Result<String, crate::api::protobuf::ApiError> {
    let scope = m
        .sessions
        .worktree_scope(cap)
        .await
        .max(ProjectScope::Project);
    Workers::new(m)
        .project_in_scope(caller, requested, scope)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))
}
