use axum::body::{Body, Bytes};
use axum::extract::{FromRequest, Request, State};
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Router};

use crate::credentials::Cap;
use crate::fonts::{Store as FontStore, font_catalog, font_object};
use crate::shared::protocol::routes;

use super::compression::gzip_remote;
use super::handlers::*;
use super::radio::{self, radio, radio_title};
use super::ws::ws_upgrade;
use super::{App, err};

/// Every root group refuses other credentials with this message, before any handler.
pub(super) const ROOT_ONLY: &str =
    "Only the root token or an agent with SlopWorld control can access this route.";
/// The user groups refuse every agent, SlopWorld control or not.
const USER_ONLY: &str =
    "Only the user can do this. It needs the root token; no agent permission or switch allows it.";

pub(crate) fn router(m: App) -> Router {
    scoped_routes(m.clone())
        .merge(shared_routes(m.clone()))
        .merge(board_routes(m.clone()))
        .merge(flow_routes(m.clone()))
        .merge(snapshot_routes(m.clone()))
        .merge(root_routes(m.clone()))
        .merge(root_preview_routes(m.clone()))
        .merge(root_io_routes(m.clone()))
        .merge(user_routes(m.clone()))
        .merge(user_io_routes(m.clone()))
        .merge(followup_routes())
        .merge(worker_routes())
        .with_state(m)
}

// Follow-ups own separate prepare and commit admission around readiness.
fn followup_routes() -> Router<App> {
    Router::new().route(routes::TASK_FOLLOWUP, post(followup_task))
}

fn scoped_routes(m: App) -> Router<App> {
    // Scoped routes revalidate credentials and hold the session boundary through each request.
    Router::new()
        // A hook can report only its own spawned task, checked by recipient identity.
        .route(routes::WORKER_TURN, post(worker_turn))
        .route(routes::SESSION, delete(destroy))
        .route(routes::WORKTREE, put(rename_worktree))
        .route(routes::SESSION_START, post(start))
        .route(routes::SESSION_RESUME, post(resume))
        .route(routes::SESSION_STOP, post(stop))
        .route(routes::SESSION_RESTART, post(restart))
        .route(routes::SESSION_LABEL, put(set_label))
        .route(routes::SESSION_STATE_RESET, post(reset_state))
        .layer(middleware::from_fn_with_state(m, scoped_request))
}

// Worker spawns and worktree creation, removal and landing take the boundary per stage,
// never across Git or the checkout's recursive delete. Land checks the agent's `land`
// permission itself. Starting checks reads Git before it queues the runs.
fn worker_routes() -> Router<App> {
    Router::new()
        .route(routes::WORKERS, post(spawn_worker))
        .route(routes::WORKTREES, post(create_worktree))
        .route(routes::WORKTREE, delete(remove_worktree))
        .route(routes::WORKTREE_LAND, post(land_worktree))
        .route(routes::CHECKS, post(start_checks))
}

fn snapshot_routes(m: App) -> Router<App> {
    Router::new()
        .route(routes::SESSIONS, get(list))
        .route(routes::SESSION, get(one))
        .route(crate::shared::protocol::WS_PATH, get(ws_upgrade))
        .layer(middleware::from_fn_with_state(m, snapshot_request))
}

async fn snapshot_request(State(m): State<App>, req: Request, next: Next) -> Response {
    if req.extensions().get::<Cap>().is_some_and(Cap::may_create) {
        // Root snapshots use accepted in-memory state. Maintenance owns external
        // reloads; a read must not queue behind lifecycle I/O or trigger it itself.
        next.run(req).await
    } else {
        bounded_request(m, req, next, true).await
    }
}

fn shared_routes(m: App) -> Router<App> {
    // These handlers keep session identity fixed but do not mutate it. Sharing the guard
    // allows terminal input while Git checkout or task persistence is in progress.
    Router::new()
        .route(routes::HEALTH, get(health))
        .route(
            routes::TASKS,
            get(list_tasks).post(create_task).delete(prune_tasks),
        )
        .route(routes::TASKS_CANCEL, post(cancel_tasks))
        .route(routes::TASKS_REMOVE, post(remove_tasks))
        .route(
            routes::TASK,
            get(one_task).post(update_task).delete(remove_task),
        )
        .route(routes::WORKTREE_PREVIEW, post(preview_worktree))
        .route(routes::WORKTREES, get(list_worktrees))
        .route(routes::CHECKS, get(list_checks))
        .route(routes::CHECK_LOG, get(check_log))
        // Reads of one session or catalog: a queued exclusive waiter would stall every
        // later shared request behind a tmux query or a /proc walk.
        .route(routes::SESSION_CWD, get(cwd))
        .route(routes::SESSION_SANDBOX, get(sandbox))
        .route(routes::SPAWNABLE_TEMPLATES, get(list_spawnable_templates))
        .route(routes::WORKER_QUEUE, get(worker_queue))
        // The caller's own briefing rules, for `slopctl prime`.
        .route(routes::BRIEFING, get(get_briefing))
        // Account quota, read-only, so agents can pace work (SW-235). It returns the retained
        // snapshot and never wakes polling, so readers add no upstream requests.
        .route(routes::USAGE, get(usage))
        .layer(middleware::from_fn_with_state(m, shared_request))
}

fn root_preview_routes(m: App) -> Router<App> {
    // Root previews are POSTs only because they carry a form; they write nothing, so
    // they share the boundary instead of taking it exclusively as root mutations do.
    Router::new()
        .route(routes::SETTINGS_PREVIEW, post(settings_preview))
        .route(routes::PROJECT_PREVIEW, post(project_preview))
        .layer(middleware::from_fn_with_state(m, require_root_shared))
}

fn board_routes(m: App) -> Router<App> {
    // Shared like `shared_routes`. A board edit may carry a pasted picture, so the body
    // limit sits outside `bounded_request`, which buffers the body before routing.
    // Reads and edits both reply with a catalog, up to megabytes on a busy board; pictures
    // are already compressed, so attachments skip gzip.
    Router::new()
        .route(
            routes::BOARDS,
            get(get_boards)
                .post(edit_board)
                .layer(middleware::from_fn(gzip_remote)),
        )
        .route(routes::BOARD_ATTACHMENT, get(get_attachment))
        .layer(middleware::from_fn_with_state(m, shared_request))
        .layer(axum::extract::DefaultBodyLimit::max(
            crate::application::boards::ATTACHMENT_LIMIT + 64 * 1024,
        ))
}

// Flows, runs and decisions (SW-690): shared like `shared_routes`, but a flow's save and
// settings change are staged and its delete exclusive (`flow_request`); handlers check the
// `flows` permission themselves. Removing runs is in `root_io_routes`, and answering in
// `user_routes`.
fn flow_routes(m: App) -> Router<App> {
    Router::new()
        .route(routes::FLOWS, get(list_flows).post(save_flow))
        .route(routes::FLOW, get(one_flow).delete(delete_flow))
        .route(routes::FLOW_SETTINGS, put(set_flow_settings))
        .route(routes::FLOW_CHECK, post(check_flow))
        .route(routes::FLOW_TEST, post(test_flow))
        .route(routes::FLOW_DRY_RUN, post(dry_run_flow))
        .route(routes::FLOW_START, post(start_flow))
        .route(routes::FLOW_RUNS, get(list_runs))
        .route(routes::FLOW_RUN, get(one_run).post(act_on_run))
        .route(routes::DECISIONS, get(list_decisions).post(ask_decision))
        .route(
            routes::DECISION,
            get(one_decision).delete(withdraw_decision),
        )
        .layer(middleware::from_fn_with_state(m, flow_request))
}

/// How `flow_routes` admits a request.
enum FlowAdmission {
    Shared,
    /// A delete: no evaluation, so the whole handler holds the exclusive boundary.
    Exclusive,
    /// A save or settings change: checks and tests run in evaluation children first, holding
    /// no boundary; the store takes the exclusive boundary for the commit alone
    /// (`application::flows`).
    Staged,
}

async fn flow_request(State(m): State<App>, req: Request, next: Next) -> Response {
    let admission = match req.extensions().get::<axum::extract::MatchedPath>() {
        Some(path) => {
            let (path, method) = (path.as_str(), req.method());
            if (path == routes::FLOWS && method == axum::http::Method::POST)
                || (path == routes::FLOW_SETTINGS && method == axum::http::Method::PUT)
            {
                FlowAdmission::Staged
            } else if path == routes::FLOW && method == axum::http::Method::DELETE {
                FlowAdmission::Exclusive
            } else {
                FlowAdmission::Shared
            }
        }
        None => FlowAdmission::Shared,
    };
    match admission {
        FlowAdmission::Shared => bounded_request(m, req, next, true).await,
        FlowAdmission::Exclusive => bounded_request(m, req, next, false).await,
        FlowAdmission::Staged => staged_request(m, req, next).await,
    }
}

/// Admission for work whose stages take the session boundary themselves: the credential is
/// rechecked and the configuration refreshed, but no boundary is held for the handler. Its
/// commit takes the boundary and rechecks the credential (`still_admits`) and the caller
/// there (`application::flows::StillAdmitted`).
async fn staged_request(m: App, req: Request, next: Next) -> Response {
    if req
        .extensions()
        .get::<Cap>()
        .is_some_and(|cap| !m.config_authority.still_admits(cap, root_generation(&req)))
    {
        return err(StatusCode::UNAUTHORIZED, "capability revoked").into_response();
    }
    crate::application::Configuration::new(&m)
        .reload_if_stale()
        .await;
    next.run(req).await
}

fn root_routes(m: App) -> Router<App> {
    // Host controls and configuration default to administrative access: the user and agents
    // with SlopWorld control.
    let fonts = FontStore::system();
    Router::new()
        .route(routes::AGENT_PERMISSIONS, put(set_agent_permissions))
        .route(routes::SESSION_CREATE, post(create))
        .route(routes::SESSION_UPDATE, put(update))
        .route(routes::TEMPLATES, get(list_templates).post(save_template))
        .route(
            routes::TEMPLATE,
            put(replace_template).delete(destroy_template),
        )
        .route(routes::TEMPLATE_CREATE, post(create_from_template))
        .route(routes::CAPABILITIES, get(capabilities))
        .route(routes::WHEREIS, get(whereis))
        .route(routes::DOCTOR, get(doctor))
        .route(routes::PROJECTS, get(list_projects).post(create_project))
        .route(
            routes::PROJECT,
            get(one_project).put(update_project).delete(destroy_project),
        )
        .route(routes::LIBRARY, get(list_library).post(create_library_item))
        .route(
            routes::LIBRARY_ITEM,
            put(update_library_item).delete(destroy_library_item),
        )
        .route(routes::LIBRARY_ITEM_RUN, post(run_library_item))
        .route(routes::INBOX, get(inbox))
        .route(routes::RUN, post(run))
        .route(routes::OPEN_APPS, get(open_apps))
        .route(routes::STATE, get(stored_states))
        .route(routes::STATE_TRASH_RESTORE, post(restore_stored_state))
        .route(routes::PRESETS, get(presets))
        .route(routes::PRESET, put(update_preset).delete(delete_preset))
        .route(routes::PRESET_COPY, post(copy_preset))
        .route(routes::CONFIG, get(get_config))
        .route(routes::CONFIG, put(put_config))
        .route(routes::CONFIG_PATCH, put(put_config_patch))
        .route(routes::RADIO_RELAY, get(radio))
        .route(routes::RADIO_RELAY_TITLE, get(radio_title))
        .route(routes::SPOTIFY_RELAY, get(radio::spotify))
        .route(routes::SPOTIFY_RELAY_TITLE, get(radio::spotify_title))
        .route(routes::AUDIO, get(audio))
        .route(routes::AUDIO_OUTPUTS, get(audio_outputs))
        .route(routes::JUKEBOX, get(jukebox))
        .route(
            routes::JUKEBOX_PRESETS,
            get(jukebox_presets).post(create_jukebox_preset),
        )
        .route(
            routes::JUKEBOX_PRESET,
            put(update_jukebox_preset).delete(delete_jukebox_preset),
        )
        .route(
            routes::JUKEBOX_LIKES,
            get(jukebox_likes)
                .post(add_jukebox_like)
                .put(edit_jukebox_likes),
        )
        .route(
            routes::BROWSE,
            get(browse).layer(middleware::from_fn(gzip_remote)),
        )
        .route(
            routes::READ,
            get(read_file).layer(middleware::from_fn(gzip_remote)),
        )
        .route(routes::FILE_STAT, get(file_stat))
        .route(routes::IMAGE, get(read_image))
        .route(routes::FIND_FILES, get(find_files))
        .route(
            routes::SEARCH,
            get(search).layer(middleware::from_fn(gzip_remote)),
        )
        .route(
            routes::FONT_CATALOG,
            get(font_catalog).layer(Extension(fonts.clone())),
        )
        .route(
            routes::FONT_OBJECT,
            get(font_object).layer(Extension(fonts)),
        )
        .layer(middleware::from_fn_with_state(m, require_root))
}

fn root_io_routes(m: App) -> Router<App> {
    // File edits, Git, host tools and state deletion never change session identity,
    // so they skip the session boundary; state deletion takes it only to detach entries.
    // App profiles are files agents mount, not session identity. Client preferences have their
    // own lock and revision check.
    // A diff pane's patch must not wait behind a long session operation.
    // Removing ended runs touches only the flow store, and must not hold up every session.
    Router::new()
        .route(routes::FLOW_RUNS_REMOVE, post(remove_runs))
        .route(routes::STATE_TRASH, delete(empty_trash))
        .route(routes::STATE_ITEM, delete(delete_stored_state))
        // A save carries the editor's baseline and its new text, each up to the read limit.
        .route(
            routes::SAVE_TEXT,
            put(save_text).layer(axum::extract::DefaultBodyLimit::max(
                2 * crate::files::preview::READ_LIMIT_BYTES + 64 * 1024,
            )),
        )
        .route(
            routes::FILES,
            post(create_file).put(rename_file).delete(remove_file),
        )
        .route(routes::GIT, get(git_status).post(git_mutation))
        .route(routes::FILE_ACTION, post(file_action))
        .route(
            routes::GIT_PATCH,
            post(git_patch).layer(middleware::from_fn(gzip_remote)),
        )
        .route(routes::JUKEBOX_RECOGNIZE, post(recognize_song))
        // Opening a player takes `transition`, then the session boundary to launch or stop
        // its terminal, like the WebSocket Audio path; holding the boundary first deadlocks.
        .route(routes::NCSPOT, post(ncspot))
        .route(routes::LIBRESPOT, post(librespot))
        .route(
            routes::CLIENT_PREFERENCES,
            get(get_client_preferences).put(put_client_preferences),
        )
        .route(routes::PROFILES, get(profiles).post(create_profile))
        .route(routes::PROFILE, delete(delete_profile))
        .route(routes::PROFILE_IMPORT, post(import_profile))
        // An upload is at most the avatar limit plus its protobuf framing.
        .route(
            routes::HOST_AVATAR,
            get(get_host_avatar)
                .put(put_host_avatar)
                .delete(delete_host_avatar)
                .layer(axum::extract::DefaultBodyLimit::max(
                    crate::host_avatar::MAX_BYTES + 64 * 1024,
                )),
        )
        .layer(middleware::from_fn_with_state(m, require_root_io))
}

/// What stays the user's even from an agent with SlopWorld control: it must not answer its
/// own questions. Two more such actions share a route with administrative ones, so their
/// owners refuse agents: approving a flow (`flows::access`) and changing the root token
/// (`handlers::config`).
fn user_routes(m: App) -> Router<App> {
    Router::new()
        .route(routes::DECISION_ANSWER, post(answer_decision))
        .layer(middleware::from_fn_with_state(m, require_user))
}

/// Browser sessions are the user's keys: one an agent paired would outlive the agent. They
/// have their own lock and root-generation check; a revocation must not wait behind, or hold
/// up, session lifecycle changes, so these skip the session boundary.
fn user_io_routes(m: App) -> Router<App> {
    Router::new()
        .route(routes::WEB_PAIR, post(mint_browser_pairing))
        .route(routes::WEB_SESSIONS, get(list_browser_sessions))
        .route(routes::WEB_SESSION, delete(revoke_browser_session))
        .layer(middleware::from_fn_with_state(m, require_user_io))
}

/// Who a root or user group admits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    /// Callers with administrative authority ([`administers`]).
    ///
    /// [`administers`]: crate::session::SessionRuntime::administers
    Root,
    /// The user alone.
    User,
}

impl Group {
    async fn check(self, m: &App, cap: &Cap) -> Result<(), Response> {
        let (admitted, refusal) = match self {
            Group::Root => (m.sessions.administers(cap).await, ROOT_ONLY),
            Group::User => (cap.may_create(), USER_ONLY),
        };
        if admitted {
            Ok(())
        } else {
            Err(err(StatusCode::FORBIDDEN, refusal).into_response())
        }
    }
}

/// Admits a root group's caller and gives the request a root generation. `auth` sets it for
/// the user; an agent's administrative request takes the current one, so a token rotation
/// ends it too.
async fn admit_root(m: &App, cap: &Cap, req: &mut Request) -> Result<(), Response> {
    Group::Root.check(m, cap).await?;
    if root_generation(req).is_none() {
        req.extensions_mut()
            .insert(super::RootGeneration(m.config_authority.root_generation()));
    }
    Ok(())
}

/// Admission without the session boundary, for `root_io_routes`.
async fn require_root_io(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    mut req: Request,
    next: Next,
) -> Response {
    if let Err(refused) = admit_root(&m, &cap, &mut req).await {
        return refused;
    }
    unbounded_request(&m, &cap, req, next).await
}

/// Admission without the session boundary, for `user_io_routes`.
async fn require_user_io(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    req: Request,
    next: Next,
) -> Response {
    if let Err(refused) = Group::User.check(&m, &cap).await {
        return refused;
    }
    unbounded_request(&m, &cap, req, next).await
}

async fn unbounded_request(m: &App, cap: &Cap, req: Request, next: Next) -> Response {
    // State deletion rechecks this again once it holds the session boundary.
    if !m.config_authority.still_admits(cap, root_generation(&req)) {
        return err(StatusCode::UNAUTHORIZED, "capability revoked").into_response();
    }
    next.run(req).await
}

fn root_generation(req: &Request) -> Option<u64> {
    req.extensions()
        .get::<super::RootGeneration>()
        .map(|generation| generation.0)
}

async fn scoped_request(State(m): State<App>, req: Request, next: Next) -> Response {
    bounded_request(m, req, next, false).await
}

async fn shared_request(State(m): State<App>, req: Request, next: Next) -> Response {
    bounded_request(m, req, next, true).await
}

async fn bounded_request(m: App, req: Request, next: Next, shared: bool) -> Response {
    grouped_request(m, req, next, shared, None).await
}

/// `group` is checked again under the boundary: an agent's switch may have been turned off
/// while the upload arrived or the request waited.
async fn grouped_request(
    m: App,
    req: Request,
    next: Next,
    shared: bool,
    group: Option<Group>,
) -> Response {
    // Read uploads before taking the session boundary: a stalled client must not block
    // lifecycle changes or revocation. Use the extractor to preserve Axum's body limit.
    let (parts, body) = req.into_parts();
    let buffered = crate::request_timing::measure(
        crate::request_timing::Phase::Body,
        Bytes::from_request(Request::from_parts(parts.clone(), body), &m),
    );
    let bytes = match buffered.await {
        Ok(bytes) => bytes,
        Err(rejection) => return rejection.into_response(),
    };
    let req = Request::from_parts(parts, Body::from(bytes));
    let operation = async {
        if req
            .extensions()
            .get::<Cap>()
            .is_some_and(|cap| !m.config_authority.still_admits(cap, root_generation(&req)))
        {
            return err(StatusCode::UNAUTHORIZED, "capability revoked").into_response();
        }
        if let (Some(group), Some(cap)) = (group, req.extensions().get::<Cap>())
            && let Err(refused) = group.check(&m, cap).await
        {
            return refused;
        }
        next.run(req).await
    };
    if shared {
        crate::application::Configuration::new(&m)
            .session_read_request(operation)
            .await
    } else {
        crate::application::Configuration::new(&m)
            .session_request(operation)
            .await
    }
}

/// Admission under the shared session boundary, for `root_preview_routes`.
async fn require_root_shared(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    mut req: Request,
    next: Next,
) -> Response {
    if let Err(refused) = admit_root(&m, &cap, &mut req).await {
        return refused;
    }
    // Root rotation and the role are rechecked under the boundary.
    grouped_request(m, req, next, true, Some(Group::Root)).await
}

/// The default-deny half of the API: everything but the session read/drive routes is the
/// client's, and an agent's only with SlopWorld control. Any other scoped grant gets 403 here
/// before a handler runs. The capability was resolved and hung on the request by `auth`, which
/// is the outer layer, so it is always present by now.
async fn require_root(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    mut req: Request,
    next: Next,
) -> Response {
    if let Err(refused) = admit_root(&m, &cap, &mut req).await {
        return refused;
    }
    if req.method() == axum::http::Method::GET || req.method() == axum::http::Method::HEAD {
        // Root reads retain their independent snapshot/I/O behavior.
        next.run(req).await
    } else {
        // Drain uploads before locking, then recheck root rotation and the role under the
        // same boundary held through mutations and owned cancellation cleanup.
        grouped_request(m, req, next, false, Some(Group::Root)).await
    }
}

/// Admission of the user alone, for `user_routes`, whose handlers all mutate.
async fn require_user(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    req: Request,
    next: Next,
) -> Response {
    if let Err(refused) = Group::User.check(&m, &cap).await {
        return refused;
    }
    grouped_request(m, req, next, false, Some(Group::User)).await
}

#[cfg(test)]
#[path = "router_tests.rs"]
mod tests;
