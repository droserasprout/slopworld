//! SW-353: the route x credential matrix. Which credentials reach a handler is decided by the
//! router group a route sits in, so this test reads the route list from router.rs itself:
//! a new route, or one moved between groups, must match a row here or the test fails.
use crate::config::{Config, SessionCfg};
use crate::shared::{protocol::TOKEN_HEADER, wire};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::middleware;
use prost::Message;
use std::collections::BTreeSet;
use tower::ServiceExt;

/// Routes an agent's scoped token may reach; its handler then checks the grant. Every other
/// registered route must refuse scoped tokens before its handler runs, except from an agent
/// with SlopWorld control, which only [`USER_ROUTES`] refuse too.
/// Adding a row here hands that route to every agent: say why beside it in router.rs.
const AGENT_ROUTES: &[(&str, &str)] = &[
    // scoped_routes: session lifecycle under the exclusive session boundary.
    ("DELETE", "SESSION"),
    ("PUT", "WORKTREE"),
    ("POST", "SESSION_START"),
    ("POST", "SESSION_RESUME"),
    ("POST", "SESSION_STOP"),
    ("POST", "SESSION_RESTART"),
    ("PUT", "SESSION_LABEL"),
    ("POST", "SESSION_STATE_RESET"),
    // worker_routes and followup_routes: the handlers check the capability themselves.
    ("POST", "WORKERS"),
    ("POST", "WORKTREES"),
    ("DELETE", "WORKTREE"),
    ("POST", "WORKTREE_LAND"),
    ("POST", "CHECKS"),
    ("POST", "TASK_FOLLOWUP"),
    // snapshot_routes
    ("GET", "SESSIONS"),
    ("GET", "SESSION"),
    ("GET", "WS_PATH"),
    // shared_routes
    ("GET", "HEALTH"),
    ("GET", "TASKS"),
    ("POST", "TASKS"),
    ("DELETE", "TASKS"),
    ("POST", "TASKS_CANCEL"),
    ("POST", "TASKS_REMOVE"),
    ("GET", "TASK"),
    ("POST", "TASK"),
    ("DELETE", "TASK"),
    ("POST", "WORKTREE_PREVIEW"),
    ("GET", "WORKTREES"),
    ("GET", "CHECKS"),
    ("GET", "CHECK_LOG"),
    ("GET", "SESSION_CWD"),
    ("GET", "SESSION_SANDBOX"),
    ("GET", "SPAWNABLE_TEMPLATES"),
    ("GET", "WORKER_QUEUE"),
    ("GET", "BRIEFING"),
    ("GET", "USAGE"),
    // flow_routes: handlers check the `flows` permission and run or decision access.
    ("GET", "FLOWS"),
    ("POST", "FLOWS"),
    ("GET", "FLOW"),
    ("DELETE", "FLOW"),
    ("PUT", "FLOW_SETTINGS"),
    ("POST", "FLOW_CHECK"),
    ("POST", "FLOW_TEST"),
    ("POST", "FLOW_DRY_RUN"),
    ("POST", "FLOW_START"),
    ("GET", "FLOW_RUNS"),
    ("GET", "FLOW_RUN"),
    ("POST", "FLOW_RUN"),
    ("GET", "DECISIONS"),
    ("POST", "DECISIONS"),
    ("GET", "DECISION"),
    ("DELETE", "DECISION"),
    // board_routes
    ("GET", "BOARDS"),
    ("POST", "BOARDS"),
    ("GET", "BOARD_ATTACHMENT"),
];

/// Routes that refuse every agent, SlopWorld control or not.
const USER_ROUTES: &[(&str, &str)] = &[
    ("POST", "DECISION_ANSWER"),
    ("POST", "WEB_PAIR"),
    ("GET", "WEB_SESSIONS"),
    ("DELETE", "WEB_SESSION"),
];

const METHODS: [&str; 6] = ["get", "post", "put", "delete", "patch", "head"];

/// Every (METHOD, constant) that router.rs registers, read from its `.route(...)` calls.
fn registered_routes() -> BTreeSet<(String, String)> {
    let source = include_str!("router.rs");
    let (source, _) = source.split_once("#[cfg(test)]").unwrap_or((source, ""));
    let mut routes = BTreeSet::new();
    for call in source.split(".route(").skip(1) {
        let arguments = balanced(call);
        let (path, handlers) = arguments.split_once(',').expect("route path");
        let path = path.trim().rsplit("::").next().unwrap().to_owned();
        let methods = method_calls(handlers);
        assert!(!methods.is_empty(), "no method for {path} in {handlers}");
        for method in methods {
            assert!(
                routes.insert((method.to_uppercase(), path.clone())),
                "{method} {path} registered twice"
            );
        }
    }
    routes
}

/// The text up to the parenthesis that closes an already opened call.
fn balanced(text: &str) -> &str {
    let mut depth = 1;
    for (at, character) in text.char_indices() {
        match character {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return text.get(..at).unwrap();
                }
            }
            _ => {}
        }
    }
    panic!("unbalanced route call: {text}");
}

/// Method routers named in a handler expression: `get(a).post(b)`, not `max(...)`.
fn method_calls(handlers: &str) -> Vec<&'static str> {
    let mut found = Vec::new();
    let mut pieces = handlers.split('(').peekable();
    while let Some(before) = pieces.next() {
        // Only text followed by an opening parenthesis names a call.
        if pieces.peek().is_none() {
            break;
        }
        let name = before
            .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .next()
            .unwrap_or_default();
        let preceded_by_path = before
            .strip_suffix(name)
            .is_some_and(|prefix| prefix.ends_with("::"));
        if let Some(method) = METHODS.into_iter().find(|method| *method == name)
            && !preceded_by_path
        {
            found.push(method);
        }
    }
    found
}

/// The path a constant names, with every parameter filled by a name nothing owns.
fn concrete_path(constant: &str) -> String {
    let template = route_path(constant);
    template
        .split('/')
        .map(|segment| {
            if segment.starts_with(':') {
                "unrelated"
            } else {
                segment
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn route_path(constant: &str) -> &'static str {
    use crate::shared::protocol::{WS_PATH, routes::*};
    macro_rules! lookup {
        ($($name:ident),* $(,)?) => {
            match constant {
                "WS_PATH" => WS_PATH,
                $(stringify!($name) => $name,)*
                other => panic!("no path for routes::{other}: add it to route_path"),
            }
        };
    }
    lookup! {
        BOARDS, BOARD_ATTACHMENT, HOST_AVATAR, HEALTH, SESSIONS, SESSION_CREATE, SESSION,
        FLOWS, FLOW, FLOW_SETTINGS, FLOW_CHECK, FLOW_TEST, FLOW_DRY_RUN, FLOW_START, FLOW_RUNS,
        FLOW_RUNS_REMOVE, FLOW_RUN, INBOX, DECISIONS, DECISION, DECISION_ANSWER,
        SESSION_UPDATE, SESSION_CWD, SESSION_SANDBOX, SESSION_START, SESSION_RESUME,
        SESSION_STOP, SESSION_RESTART, SESSION_LABEL, SESSION_STATE_RESET, SETTINGS_PREVIEW,
        BRIEFING, TEMPLATES, SPAWNABLE_TEMPLATES, TEMPLATE, TEMPLATE_CREATE, TASKS, AGENT_PERMISSIONS,
        TASK_FOLLOWUP, TASKS_CANCEL, TASKS_REMOVE, TASK, CAPABILITIES, WHEREIS, DOCTOR, PROJECTS,
        PROJECT_PREVIEW, PROJECT, LIBRARY, LIBRARY_ITEM,
        LIBRARY_ITEM_RUN, RUN, WORKTREES, WORKTREE_PREVIEW, WORKTREE, WORKTREE_LAND, CHECKS, CHECK_LOG, WORKERS, WORKER_QUEUE,
        FILE_ACTION, OPEN_APPS, STATE, STATE_TRASH, STATE_ITEM, STATE_TRASH_RESTORE, PRESETS,
        PRESET, PRESET_COPY, PROFILES, PROFILE, PROFILE_IMPORT, CONFIG, CONFIG_PATCH, USAGE,
        AUDIO, NCSPOT, LIBRESPOT, JUKEBOX, AUDIO_OUTPUTS, JUKEBOX_PRESETS, JUKEBOX_PRESET,
        JUKEBOX_LIKES, JUKEBOX_RECOGNIZE, BROWSE, FILE_STAT, READ, SAVE_TEXT, GIT_PATCH, IMAGE,
        FILES, FIND_FILES, SEARCH, GIT, CLIENT_PREFERENCES, WEB_PAIR, WEB_SESSIONS, WEB_SESSION,
        FONT_CATALOG, FONT_OBJECT, RADIO_RELAY, RADIO_RELAY_TITLE, SPOTIFY_RELAY,
        SPOTIFY_RELAY_TITLE,
    }
}

#[test]
fn the_route_reader_sees_every_method_and_only_methods() {
    assert_eq!(
        method_calls(" get(list_tasks).post(create_task).delete(prune_tasks)"),
        ["get", "post", "delete"]
    );
    assert_eq!(
        method_calls(" put(save_text).layer(axum::extract::DefaultBodyLimit::max(2 * x))"),
        ["put"]
    );
    assert_eq!(
        method_calls(" get(font_object).layer(Extension(fonts))"),
        ["get"]
    );
    let routes = registered_routes();
    assert!(routes.contains(&("POST".into(), "RUN".into())));
    assert!(routes.contains(&("PUT".into(), "CONFIG_PATCH".into())));
    assert!(routes.contains(&("GET".into(), "WS_PATH".into())));
    // Spot check against the router's size, so a reader that silently matched nothing fails.
    assert!(routes.len() > 90, "{} routes", routes.len());
}

#[tokio::test]
async fn scoped_tokens_reach_only_agent_routes_and_no_route_admits_a_missing_or_wrong_token() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let routes = registered_routes();
    for (method, constant) in AGENT_ROUTES.iter().chain(USER_ROUTES) {
        assert!(
            routes.contains(&((*method).to_owned(), (*constant).to_owned())),
            "stale agent or user route {method} {constant}"
        );
    }

    let owner = crate::application::test_application(Config {
        sessions: vec![
            SessionCfg::named("grantor"),
            SessionCfg::named("target"),
            SessionCfg::named("unrelated"),
        ],
        ..Default::default()
    });
    let app = super::router(owner.clone())
        .layer(middleware::from_fn_with_state(owner.clone(), crate::auth))
        .layer(middleware::from_fn(
            super::super::protobuf::normalize_errors,
        ));
    let scoped = owner.sessions.mint_grant("grantor".into()).await.unwrap();

    let request = |method: &str, path: &str, token: Option<&str>| {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(token) = token {
            request = request.header(TOKEN_HEADER, token);
        }
        let request = request.body(Body::empty()).unwrap();
        let app = app.clone();
        let label = format!("{method} {path}");
        async move {
            let response =
                tokio::time::timeout(std::time::Duration::from_secs(20), app.oneshot(request))
                    .await
                    .unwrap_or_else(|_| panic!("{label} stalled"))
                    .unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
                .await
                .unwrap();
            let error = if status.is_client_error() || status.is_server_error() {
                wire::Error::decode(bytes.as_ref())
                    .map(|error| error.error)
                    .unwrap_or_default()
            } else {
                String::new()
            };
            (status, error)
        }
    };

    for (method, constant) in &routes {
        let path = concrete_path(constant);
        let agent = AGENT_ROUTES
            .iter()
            .any(|(m, c)| m == method && c == constant);
        for token in [None, Some("wrong")] {
            let (status, _) = request(method, &path, token).await;
            assert_eq!(
                status,
                StatusCode::UNAUTHORIZED,
                "{method} {path} {token:?}"
            );
        }
        let user = USER_ROUTES
            .iter()
            .any(|(m, c)| m == method && c == constant);
        let (status, error) = request(method, &path, Some(&scoped)).await;
        if agent {
            assert_ne!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
            assert_ne!(error, super::ROOT_ONLY, "{method} {path}");
        } else {
            // Refused by the group's admission, so no handler ran.
            let refusal = if user {
                super::USER_ONLY
            } else {
                super::ROOT_ONLY
            };
            assert_eq!(
                (status, error.as_str()),
                (StatusCode::FORBIDDEN, refusal),
                "{method} {path} reached a root handler"
            );
        }
    }

    // Nothing above may have touched the session no grant names.
    let config = owner.config_authority.snapshot().await;
    assert!(
        config
            .sessions
            .iter()
            .any(|session| session.name == "unrelated")
    );
}

/// A flow's save, settings change and delete write configuration, which takes the exclusive
/// session boundary: the router admits them exclusively (a shared admission would make the
/// commit panic), and each commits through the full stack.
#[tokio::test]
async fn flow_changes_are_admitted_exclusively_and_commit_through_the_router() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let owner = crate::application::test_application(Config {
        projects: vec![crate::config::ProjectCfg::at("own", "/tmp").with_id("0123456789abcdef")],
        ..Default::default()
    });
    let app = super::router(owner.clone())
        .layer(middleware::from_fn_with_state(owner.clone(), crate::auth))
        .layer(middleware::from_fn(
            super::super::protobuf::normalize_errors,
        ));
    let send = |method: &str, path: &str, body: Vec<u8>| {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(TOKEN_HEADER, "test-root-token")
            .header(crate::shared::protocol::SESSION_HEADER, crate::tasks::HOST)
            .header("content-type", crate::shared::http_wire::CONTENT_TYPE)
            .body(Body::from(body))
            .unwrap();
        let app = app.clone();
        let label = format!("{method} {path}");
        async move {
            let response =
                tokio::time::timeout(std::time::Duration::from_secs(20), app.oneshot(request))
                    .await
                    .unwrap_or_else(|_| panic!("{label} stalled"))
                    .unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
                .await
                .unwrap();
            assert_eq!(
                status,
                StatusCode::OK,
                "{label}: {:?}",
                wire::Error::decode(bytes.as_ref())
            );
        }
    };
    let text = "def main():\n    return 1\n\nflow(name=\"M\", on=start(), main=main)\n";
    send(
        "POST",
        "/api/flows",
        wire::FlowSave {
            project: "own".into(),
            name: "m".into(),
            text: text.into(),
            ..Default::default()
        }
        .encode_to_vec(),
    )
    .await;
    send(
        "PUT",
        "/api/flows/own/m/settings",
        wire::FlowSettings {
            mode: Some("dry_run".into()),
            ..Default::default()
        }
        .encode_to_vec(),
    )
    .await;
    let mode = |config: &Config| {
        config.projects[0]
            .flows
            .get("m")
            .map(|settings| settings.mode)
    };
    assert_eq!(
        mode(&*owner.config_authority.snapshot().await),
        Some(crate::flows::store::FlowMode::DryRun)
    );
    send("DELETE", "/api/flows/own/m", Vec::new()).await;
    assert_eq!(mode(&*owner.config_authority.snapshot().await), None);
}

/// A save's check and tests run in evaluation children before its commit, and the router
/// holds no session boundary for them: while they run (paused here, as tests that spin
/// would), shared requests and exclusive session work go on.
#[tokio::test]
async fn a_save_admitted_through_the_router_holds_no_boundary_while_its_tests_run() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let owner = crate::application::test_application(Config {
        projects: vec![crate::config::ProjectCfg::at("own", "/tmp").with_id("0123456789abcdef")],
        ..Default::default()
    });
    let app = super::router(owner.clone())
        .layer(middleware::from_fn_with_state(owner.clone(), crate::auth))
        .layer(middleware::from_fn(
            super::super::protobuf::normalize_errors,
        ));
    let request = |method: &str, path: &str, body: Vec<u8>| {
        Request::builder()
            .method(method)
            .uri(path)
            .header(TOKEN_HEADER, "test-root-token")
            .header(crate::shared::protocol::SESSION_HEADER, crate::tasks::HOST)
            .header("content-type", crate::shared::http_wire::CONTENT_TYPE)
            .body(Body::from(body))
            .unwrap()
    };
    let (reached, release) = crate::test_support::pause(&owner.services.flows.check_pause);
    let saving = tokio::spawn(app.clone().oneshot(request(
        "POST",
        "/api/flows",
        wire::FlowSave {
            project: "own".into(),
            name: "m".into(),
            text: "def main():\n    return 1\n\nflow(name=\"M\", on=start(), main=main)\n".into(),
            test_text: Some(
                "def test_one():\n    r = run_flow(inputs={}, script=[])\n    assert_eq(r.value, 1)\n"
                    .into(),
            ),
            ..Default::default()
        }
        .encode_to_vec(),
    )));
    reached.notified().await;

    let listed = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        app.clone()
            .oneshot(request("GET", "/api/flows", Vec::new())),
    )
    .await
    .expect("a shared request goes on while the save's tests run")
    .unwrap();
    assert_eq!(listed.status(), StatusCode::OK);
    tokio::time::timeout(
        std::time::Duration::from_secs(20),
        owner.sessions.session_operation(async {}),
    )
    .await
    .expect("exclusive session work goes on while the save's tests run");

    release.notify_one();
    let saved = tokio::time::timeout(std::time::Duration::from_secs(20), saving)
        .await
        .expect("the save ends")
        .expect("joined")
        .unwrap();
    assert_eq!(saved.status(), StatusCode::OK);
}

/// A flow app with project `own` and agent `alice` (flows: own), behind the router.
fn flow_fixture() -> (crate::application::Application, axum::Router) {
    let mut alice = SessionCfg::named("alice");
    alice.project = "own".into();
    alice.state_id = "aaaaaaaaaaaaaaaa".into();
    alice.permissions.flows = crate::config::ProjectScope::Project;
    let owner = crate::application::test_application(Config {
        projects: vec![crate::config::ProjectCfg::at("own", "/tmp").with_id("0123456789abcdef")],
        sessions: vec![alice],
        ..Default::default()
    });
    let app = super::router(owner.clone())
        .layer(middleware::from_fn_with_state(owner.clone(), crate::auth))
        .layer(middleware::from_fn(
            super::super::protobuf::normalize_errors,
        ));
    (owner, app)
}

/// Sends a save of flow `m` with `token` as `session`, holds it at its check while `meanwhile`
/// runs, then lets it go on: its status and error, and whether `m` was written.
async fn save_while<F: std::future::Future<Output = ()>>(
    owner: &crate::application::Application,
    app: &axum::Router,
    token: &str,
    session: &str,
    meanwhile: F,
) -> (StatusCode, String, bool) {
    let (reached, release) = crate::test_support::pause(&owner.services.flows.check_pause);
    let request = Request::builder()
        .method("POST")
        .uri("/api/flows")
        .header(TOKEN_HEADER, token)
        .header(crate::shared::protocol::SESSION_HEADER, session)
        .header("content-type", crate::shared::http_wire::CONTENT_TYPE)
        .body(Body::from(
            wire::FlowSave {
                project: "own".into(),
                name: "m".into(),
                text: "def main():\n    return 1\n\nflow(name=\"M\", on=start(), main=main)\n"
                    .into(),
                ..Default::default()
            }
            .encode_to_vec(),
        ))
        .unwrap();
    let saving = tokio::spawn(app.clone().oneshot(request));
    tokio::time::timeout(std::time::Duration::from_secs(20), reached.notified())
        .await
        .expect("the save reached its check");
    meanwhile.await;
    release.notify_one();
    let response = tokio::time::timeout(std::time::Duration::from_secs(20), saving)
        .await
        .expect("the save ends")
        .expect("joined")
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let error = wire::Error::decode(bytes.as_ref())
        .map(|error| error.error)
        .unwrap_or_default();
    let written = crate::application::flows::Flows::new(owner).has_flow("0123456789abcdef", "m");
    (status, error, written)
}

/// The router admits a save staged, holding no boundary while it checks; its commit asks the
/// credential again under the boundary, so one rotated or revoked meanwhile writes nothing.
#[tokio::test]
async fn a_save_whose_credential_is_revoked_while_it_checks_answers_401() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    // The root token rotates.
    let (owner, app) = flow_fixture();
    let rotated = save_while(&owner, &app, "test-root-token", crate::tasks::HOST, async {
        let mut config = Config::clone(&*owner.config_authority.snapshot().await);
        config.daemon.token = "rotated-root-token".into();
        owner
            .config_authority
            .publish_config(crate::config::transactions::ConfigChange {
                new: config,
                root_token_changed: true,
            })
            .await;
    })
    .await;
    assert_eq!(
        rotated,
        (StatusCode::UNAUTHORIZED, "capability revoked".into(), false)
    );

    // Alice's scoped grant is revoked; her session lives on.
    let (owner, app) = flow_fixture();
    let token = owner.sessions.mint_grant("alice".into()).await.unwrap();
    let revoked = save_while(&owner, &app, &token, "alice", async {
        owner.sessions.revoke_grants("alice").await.unwrap();
    })
    .await;
    assert_eq!(
        revoked,
        (StatusCode::UNAUTHORIZED, "capability revoked".into(), false)
    );
}

/// A save admitted as an agent commits only as that agent: one removed or renamed while the
/// save checks is refused at the commit (`still_caller`).
#[tokio::test]
async fn a_save_whose_agent_changes_while_it_checks_answers_403() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let (owner, app) = flow_fixture();
    let removed = save_while(&owner, &app, "test-root-token", "alice", async {
        crate::application::Configuration::new(&owner)
            .remove_agent_record("alice")
            .await
            .unwrap();
    })
    .await;
    assert_eq!(
        (removed.0, removed.2),
        (StatusCode::FORBIDDEN, false),
        "{}",
        removed.1
    );

    let (owner, app) = flow_fixture();
    let renamed = save_while(&owner, &app, "test-root-token", "alice", async {
        crate::application::Configuration::new(&owner)
            .update_cfg(crate::config::transactions::ConfigMutation::Agents, |cfg| {
                for session in &mut cfg.sessions {
                    if session.name == "alice" {
                        session.name = "alicia".into();
                    }
                }
                Ok(())
            })
            .await
            .unwrap();
    })
    .await;
    assert_eq!(
        (renamed.0, renamed.2),
        (StatusCode::FORBIDDEN, false),
        "{}",
        renamed.1
    );
}

#[tokio::test]
async fn an_agent_with_the_flows_permission_may_not_remove_runs() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let (owner, app) = flow_fixture();
    let scoped = owner.sessions.mint_grant("alice".into()).await.unwrap();
    let request = Request::builder()
        .method("POST")
        .uri("/api/runs/remove")
        .header(TOKEN_HEADER, scoped)
        .header(crate::shared::protocol::SESSION_HEADER, "alice")
        .header("content-type", crate::shared::http_wire::CONTENT_TYPE)
        .body(Body::from(
            wire::RunsRemove {
                ids: vec!["r1".into()],
            }
            .encode_to_vec(),
        ))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let bytes = axum::body::to_bytes(response.into_body(), 1024)
        .await
        .unwrap();
    assert_eq!(
        wire::Error::decode(bytes.as_ref()).unwrap().error,
        super::ROOT_ONLY
    );
}

#[tokio::test]
async fn slopworld_control_does_not_open_the_users_routes() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let owner = crate::application::test_application(Config {
        sessions: vec![controller("agent")],
        ..Default::default()
    });
    let app = super::router(owner.clone())
        .layer(middleware::from_fn_with_state(owner.clone(), crate::auth));
    let agent = owner.sessions.mint_grant("agent".into()).await.unwrap();
    for (method, constant) in USER_ROUTES {
        let path = concrete_path(constant);
        let (status, error) = send(&app, method, &path, &agent, Body::empty()).await;
        assert_eq!(
            (status, error.as_str()),
            (StatusCode::FORBIDDEN, super::USER_ONLY),
            "{method} {path} admitted an agent"
        );
    }
}

/// An agent whose SlopWorld control switch is on.
fn controller(name: &str) -> SessionCfg {
    let mut session = SessionCfg::named(name);
    session.allow.insert("slopworld".into(), true);
    session
}

/// `method path` with `token` and an encoded `body`: its status and error.
async fn send(
    app: &axum::Router,
    method: &str,
    path: &str,
    token: &str,
    body: impl Into<Body>,
) -> (StatusCode, String) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(TOKEN_HEADER, token)
        .header("content-type", crate::shared::http_wire::CONTENT_TYPE)
        .body(body.into())
        .unwrap();
    let response = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        app.clone().oneshot(request),
    )
    .await
    .expect("the request ends")
    .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    let error = if status.is_success() {
        String::new()
    } else {
        wire::Error::decode(bytes.as_ref())
            .map(|error| error.error)
            .unwrap_or_default()
    };
    (status, error)
}

/// One route of each root group, and a shared one whose `all` is administrative.
const ADMINISTRATIVE: [(&str, &str); 4] = [
    ("GET", "/api/templates"),
    ("POST", "/api/settings/preview"),
    ("GET", "/api/profiles"),
    ("GET", "/api/tasks?all=true"),
];

#[tokio::test]
async fn slopworld_control_opens_root_routes_at_once_and_never_to_workers() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let worker = SessionCfg {
        worker: true,
        ..controller("worker")
    };
    let owner = crate::application::test_application(Config {
        sessions: vec![SessionCfg::named("agent"), worker],
        ..Default::default()
    });
    let app = super::router(owner.clone())
        .layer(middleware::from_fn_with_state(owner.clone(), crate::auth));
    let agent = owner.sessions.mint_grant("agent".into()).await.unwrap();
    let worker = owner.sessions.mint_grant("worker".into()).await.unwrap();
    // The agent's own switch, the one every agent inherits, and whether the role applies.
    for (own, global, expected) in [
        (None, false, false),
        (Some(true), false, true),
        (Some(false), true, false),
        (None, true, true),
        (None, false, false),
    ] {
        {
            let mut config = owner.config_authority.write().await;
            config.defaults.allow.insert("slopworld".into(), global);
            let allow = &mut config.sessions[0].allow;
            allow.clear();
            allow.extend(own.map(|on| ("slopworld".to_owned(), on)));
        }
        for (method, path) in ADMINISTRATIVE {
            let (status, error) = send(&app, method, path, &agent, Body::empty()).await;
            assert_eq!(
                status != StatusCode::FORBIDDEN,
                expected,
                "{method} {path} with own {own:?}, global {global}: {status} {error}"
            );
            let (status, _) = send(&app, method, path, &worker, Body::empty()).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "worker {method} {path}");
        }
    }
}

/// A `daemon` settings patch that sets `path` from `daemon`.
fn daemon_patch(path: &str, daemon: &serde_json::Value) -> Vec<u8> {
    let values = serde_json::from_value(serde_json::json!({ "daemon": daemon })).unwrap();
    wire::ConfigPatch {
        paths: vec![path.into()],
        values: Some(values),
    }
    .encode_to_vec()
}

#[tokio::test]
async fn slopworld_control_edits_settings_but_not_the_root_token() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let owner = crate::application::test_application(Config {
        sessions: vec![controller("agent")],
        ..Default::default()
    });
    let app = super::router(owner.clone())
        .layer(middleware::from_fn_with_state(owner.clone(), crate::auth));
    let agent = owner.sessions.mint_grant("agent".into()).await.unwrap();
    let root = owner.config_authority.snapshot().await.daemon.token.clone();

    let token = daemon_patch("daemon.token", &serde_json::json!({ "token": "mine" }));
    let (status, error) = send(&app, "PUT", "/api/config/patch", &agent, token.clone()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert!(error.contains("Only the user can change the root token"));
    let replacement = wire::ReplaceConfigRequest {
        text: "[daemon]\nbind = '127.0.0.1:7717'\ntoken = 'mine'\n".into(),
    };
    let (status, error) = send(
        &app,
        "PUT",
        "/api/config",
        &agent,
        replacement.encode_to_vec(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(owner.config_authority.snapshot().await.daemon.token, root);

    let setting = daemon_patch(
        "daemon.claude_credentials",
        &serde_json::json!({ "claude_credentials": "/tmp/claude" }),
    );
    let (status, error) = send(&app, "PUT", "/api/config/patch", &agent, setting).await;
    assert_eq!(status, StatusCode::OK, "{error}");

    let (status, error) = send(&app, "PUT", "/api/config/patch", &root, token).await;
    assert_eq!(status, StatusCode::OK, "{error}");
    assert_eq!(owner.config_authority.snapshot().await.daemon.token, "mine");
}

/// The switch is read again once the upload is in and the request holds the boundary.
#[tokio::test]
async fn turning_slopworld_control_off_stops_a_request_still_uploading() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let owner = crate::application::test_application(Config {
        sessions: vec![controller("agent")],
        ..Default::default()
    });
    let app = super::router(owner.clone())
        .layer(middleware::from_fn_with_state(owner.clone(), crate::auth));
    let agent = owner.sessions.mint_grant("agent".into()).await.unwrap();
    let (entered, observed) = tokio::sync::oneshot::channel();
    let (release, resume) = tokio::sync::oneshot::channel::<()>();
    let body = daemon_patch(
        "daemon.claude_credentials",
        &serde_json::json!({ "claude_credentials": "/tmp/late" }),
    );
    let upload = Body::from_stream(futures::stream::once(async move {
        entered.send(()).unwrap();
        resume.await.unwrap();
        Ok::<_, std::io::Error>(body)
    }));
    let sending =
        tokio::spawn(async move { send(&app, "PUT", "/api/config/patch", &agent, upload).await });
    observed.await.unwrap();
    owner.config_authority.write().await.sessions[0]
        .allow
        .clear();
    release.send(()).unwrap();
    let (status, error) = sending.await.unwrap();
    assert_eq!(
        (status, error.as_str()),
        (StatusCode::FORBIDDEN, super::ROOT_ONLY)
    );
}

/// The same for a route without the boundary, whose change starts right after the upload.
#[tokio::test]
async fn turning_slopworld_control_off_stops_a_file_change_still_uploading() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    let owner = crate::application::test_application(Config {
        sessions: vec![controller("agent")],
        ..Default::default()
    });
    let app = super::router(owner.clone())
        .layer(middleware::from_fn_with_state(owner.clone(), crate::auth));
    let agent = owner.sessions.mint_grant("agent".into()).await.unwrap();
    let create = |name: &str| {
        wire::FileReq {
            path: Some(root.display().to_string()),
            name: Some(name.into()),
            kind: Some("file".into()),
        }
        .encode_to_vec()
    };
    let (status, error) = send(&app, "POST", "/api/files", &agent, create("early")).await;
    assert_eq!(status, StatusCode::OK, "{error}");
    assert!(root.join("early").exists());

    let (entered, observed) = tokio::sync::oneshot::channel();
    let (release, resume) = tokio::sync::oneshot::channel::<()>();
    let body = create("late");
    let upload = Body::from_stream(futures::stream::once(async move {
        entered.send(()).unwrap();
        resume.await.unwrap();
        Ok::<_, std::io::Error>(body)
    }));
    let sending =
        tokio::spawn(async move { send(&app, "POST", "/api/files", &agent, upload).await });
    observed.await.unwrap();
    owner.config_authority.write().await.sessions[0]
        .allow
        .clear();
    release.send(()).unwrap();
    let (status, error) = sending.await.unwrap();
    assert_eq!(
        (status, error.as_str()),
        (StatusCode::FORBIDDEN, super::ROOT_ONLY)
    );
    assert!(!root.join("late").exists());
}

#[tokio::test]
async fn slopworld_control_does_not_approve_flows() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let (owner, app) = flow_fixture();
    owner.config_authority.write().await.sessions[0]
        .allow
        .insert("slopworld".into(), true);
    let token = owner.sessions.mint_grant("alice".into()).await.unwrap();
    let (status, error, written) = save_while(&owner, &app, &token, "alice", async {}).await;
    assert_eq!((status, written), (StatusCode::OK, true), "{error}");
    let approve = wire::FlowSettings {
        approved: Some(true),
        ..Default::default()
    };
    let (status, error) = send(
        &app,
        "PUT",
        "/api/flows/own/m/settings",
        &token,
        approve.encode_to_vec(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(error, "Only the user approves flows.");
    let config = owner.config_authority.snapshot().await;
    assert_eq!(
        config.projects[0].flows["m"].approval,
        crate::config::FlowApproval::Pending
    );
}
