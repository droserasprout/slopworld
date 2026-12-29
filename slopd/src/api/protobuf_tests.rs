use super::*;
use crate::api::handlers::config_patch;
use axum::{Extension, body::Body};
use serde_json::json;
use tower::ServiceExt;

#[tokio::test]
async fn optional_bodies_reject_malformed_or_mistyped_content_instead_of_defaulting() {
    let manager = crate::application::test_application(crate::config::Config::default());
    let app = crate::api::router(manager).layer(Extension(crate::credentials::Cap::Root));
    let post = |path: &str, content_type: &str, body: &'static [u8]| {
        axum::http::Request::post(path)
            .header(header::CONTENT_TYPE, content_type)
            .body(Body::from(body))
            .unwrap()
    };
    for (request, status) in [
        (
            post("/api/library/missing/run", "text/plain", b"\x0a\x01p"),
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
        ),
        (
            post("/api/library/missing/run", CONTENT_TYPE, b"\xff\xff"),
            StatusCode::BAD_REQUEST,
        ),
        (
            post("/api/presets/agent/missing/copy", CONTENT_TYPE, b"\xff\xff"),
            StatusCode::BAD_REQUEST,
        ),
        (
            post(
                "/api/presets/agent/missing/copy",
                "text/plain",
                b"\x0a\x01x",
            ),
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
        ),
    ] {
        let path = request.uri().to_string();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), status, "{path}");
    }
}

#[tokio::test]
async fn an_empty_optional_body_is_absent() {
    let request = axum::http::Request::post("/").body(Body::empty()).unwrap();
    let OptionalProto(body) = OptionalProto::<wire::RunWhere>::from_request(request, &())
        .await
        .unwrap();
    assert!(body.is_none());
}

#[tokio::test]
async fn shared_health_and_task_routes_continue_during_worktree_guard() {
    let manager = crate::application::test_application(crate::config::Config::default());
    let app = crate::api::router(manager.clone()).layer(Extension(crate::credentials::Cap::Root));
    let (release, wait) = tokio::sync::oneshot::channel::<()>();
    let (started, started_wait) = tokio::sync::oneshot::channel();
    let checkout = manager.sessions.session_read_operation(async {
        started.send(()).unwrap();
        wait.await.unwrap();
    });
    tokio::pin!(checkout);
    tokio::select! {
        () = checkout.as_mut() => panic!("checkout guard ended early"),
        _ = started_wait => {},
    }
    for path in ["/api/health", "/api/tasks"] {
        let response = tokio::time::timeout(
            std::time::Duration::from_secs(20),
            app.clone().oneshot(
                Request::builder()
                    .uri(path)
                    .header(crate::shared::protocol::SESSION_HEADER, "host")
                    .body(Body::empty())
                    .unwrap(),
            ),
        )
        .await
        .expect("route stalled behind the worktree guard")
        .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
    }
    release.send(()).unwrap();
    checkout.await;
}

#[tokio::test]
async fn read_only_session_routes_and_root_previews_share_the_session_boundary() {
    let manager = crate::application::test_application(crate::config::Config::default());
    let app = crate::api::router(manager.clone()).layer(Extension(crate::credentials::Cap::Root));
    let (release, wait) = tokio::sync::oneshot::channel::<()>();
    let (started, started_wait) = tokio::sync::oneshot::channel();
    // A shared holder such as a worktree listing. An exclusive request would wait for it.
    let reader = manager.sessions.session_read_operation(async {
        started.send(()).unwrap();
        wait.await.unwrap();
    });
    tokio::pin!(reader);
    tokio::select! {
        () = reader.as_mut() => panic!("read guard ended early"),
        _ = started_wait => {},
    }
    let get = |path: &str| {
        Request::get(path)
            .header(crate::shared::protocol::SESSION_HEADER, "host")
            .body(Body::empty())
            .unwrap()
    };
    let preview = |path: &str| {
        Request::post(path)
            .header(header::CONTENT_TYPE, CONTENT_TYPE)
            .body(Body::empty())
            .unwrap()
    };
    for request in [
        get("/api/sessions/missing/cwd"),
        get("/api/sessions/missing/sandbox"),
        get("/api/templates/spawnable"),
        get("/api/workers/queue"),
        preview("/api/settings/preview"),
        preview("/api/projects/preview"),
    ] {
        let path = request.uri().to_string();
        let response = tokio::time::timeout(
            std::time::Duration::from_secs(20),
            app.clone().oneshot(request),
        )
        .await
        .unwrap_or_else(|_| panic!("{path} waited for the exclusive session boundary"))
        .unwrap();
        assert_ne!(response.status(), StatusCode::METHOD_NOT_ALLOWED, "{path}");
        assert_ne!(response.status(), StatusCode::FORBIDDEN, "{path}");
    }
    release.send(()).unwrap();
    reader.await;
}

/// The scoped middleware holds the exclusive boundary for a whole request, so the
/// worktree DELETE must not be scoped: its checkout stage would run under it.
#[tokio::test]
async fn worktree_removal_route_deletes_the_checkout_with_no_session_boundary_held() {
    const TREE: &str = "1111111111111111";
    let project = crate::config::ProjectCfg::at("repo", "/tmp").with_id("2222222222222222");
    let runtime = crate::session::test_manager(crate::config::Config {
        projects: vec![project.clone()],
        ..Default::default()
    });
    let checkout = runtime.cfg_path().parent().unwrap().join("external");
    std::fs::create_dir(&checkout).unwrap();
    runtime
        .save_worktrees(&crate::worktrees::Store {
            worktrees: vec![crate::worktrees::Worktree {
                id: TREE.into(),
                name: "external".into(),
                repository: "/tmp/.git".into(),
                project_id: project.id,
                path: checkout.to_string_lossy().into_owned(),
                phase: crate::worktrees::WorktreePhase::Ready,
                ..Default::default()
            }],
        })
        .await
        .unwrap();
    let (reached, release) = crate::test_support::pause(&runtime.worktree_removal_pause);
    let app = crate::api::router(crate::application::Application::from_runtime(&runtime))
        .layer(Extension(crate::credentials::Cap::Root));
    let request = Request::delete(format!("/api/worktrees/{TREE}?project=repo"))
        .body(Body::empty())
        .unwrap();
    let removal = tokio::spawn(app.oneshot(request));
    let duration = std::time::Duration::from_secs(5);
    tokio::time::timeout(duration, reached.notified())
        .await
        .expect("the removal never reached its checkout stage");

    tokio::time::timeout(duration, runtime.session_operation(async {}))
        .await
        .expect("the DELETE request held the exclusive boundary across the checkout stage");

    release.notify_one();
    let response = tokio::time::timeout(duration, removal)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(runtime.worktree_records().worktrees.is_empty());
}

#[tokio::test]
async fn root_tool_routes_run_outside_the_exclusive_session_boundary() {
    let manager = crate::application::test_application(crate::config::Config::default());
    let app = crate::api::router(manager.clone()).layer(Extension(crate::credentials::Cap::Root));
    let (release, wait) = tokio::sync::oneshot::channel::<()>();
    let (started, started_wait) = tokio::sync::oneshot::channel();
    let mutation = manager.sessions.session_operation(async {
        started.send(()).unwrap();
        wait.await.unwrap();
    });
    tokio::pin!(mutation);
    tokio::select! {
        () = mutation.as_mut() => panic!("mutation guard ended early"),
        _ = started_wait => {},
    }
    let repo = tempfile::tempdir().unwrap();
    crate::test_support::run_git(repo.path(), &["init", "--quiet"]);
    let patch = wire::GitPatchReq {
        root: repo.path().to_string_lossy().into_owned(),
        mode: "working".into(),
        ..Default::default()
    }
    .encode_to_vec();
    let preferences = wire::ClientPreferencesUpdate {
        expected_revision: Some(0),
        device_json: Some(r#"{"fold":true}"#.into()),
        ..Default::default()
    }
    .encode_to_vec();
    let file = wire::FileReq {
        path: repo.path().to_string_lossy().into_owned().into(),
        name: Some("new.txt".into()),
        kind: Some("file".into()),
    }
    .encode_to_vec();
    for (request, body) in [
        (Request::post("/api/git/patch"), patch),
        (Request::put("/api/client/preferences/laptop"), preferences),
        (Request::post("/api/files"), file),
    ] {
        let request = request
            .header(header::CONTENT_TYPE, CONTENT_TYPE)
            .body(Body::from(body))
            .unwrap();
        let response = tokio::time::timeout(
            std::time::Duration::from_secs(20),
            app.clone().oneshot(request),
        )
        .await
        .expect("root tool route waited for the session boundary")
        .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }
    release.send(()).unwrap();
    mutation.await;
}

#[tokio::test]
async fn read_routes_emit_the_declared_binary_payloads() {
    let manager = crate::application::test_application(crate::config::Config::default());
    std::fs::write(
        manager.sessions.cfg_path(),
        toml::to_string(&crate::config::Config::default()).unwrap(),
    )
    .unwrap();
    let app = crate::api::router(manager).layer(Extension(crate::credentials::Cap::Root));
    for path in [
        "/api/health",
        "/api/sessions",
        "/api/projects",
        "/api/library",
        "/api/templates",
        "/api/presets",
        "/api/config",
        "/api/capabilities",
        "/api/usage",
        "/api/audio",
        "/api/jukebox",
        "/api/tasks",
        "/api/browse?path=/tmp",
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(path)
                    .header(crate::shared::protocol::SESSION_HEADER, "host")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            CONTENT_TYPE,
            "{path}"
        );
        let bytes = axum::body::to_bytes(response.into_body(), 32 * 1024 * 1024)
            .await
            .unwrap();
        assert_eq!(
            status,
            StatusCode::OK,
            "{path}: {:?}",
            wire::Error::decode(bytes.as_ref())
        );
        let value = crate::shared::http_wire::decode_response("GET", path, &bytes).unwrap();
        if path == "/api/health" {
            assert_eq!(value["protocol_version"], 2);
        }
        if path == "/api/config" {
            assert!(value["metadata"]["defaults"]["daemon"].is_object());
        }
        if path == "/api/presets" {
            assert!(value["presets"].is_array());
        }
    }
}

#[tokio::test]
async fn config_read_preserves_stored_host_identity_without_exposing_it_on_the_wire() {
    let mut cfg = crate::config::Config::default();
    cfg.daemon.token = "private-token".into();
    cfg.host_terminals.push(crate::config::HostTerminalCfg {
        id: "0123456789abcdef".into(),
        name: "shell".into(),
        label: Some("Terminal".into()),
        path: "/tmp".into(),
        autostart: false,
        ..Default::default()
    });
    cfg.host_terminals.push(crate::config::HostTerminalCfg {
        id: "fedcba9876543210".into(),
        name: "autostarted".into(),
        ..Default::default()
    });
    let manager = crate::application::test_application(cfg.clone());
    let settings = std::fs::read_to_string(manager.sessions.cfg_path()).unwrap();
    let app = crate::api::router(manager.clone()).layer(Extension(crate::credentials::Cap::Root));
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/config")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let result = wire::ConfigResult::decode(bytes).unwrap();
    assert!(!result.text.contains("private-token"));
    let values = result.values.unwrap();
    let host = &values.host_terminal[0];
    assert_eq!(host.name, "shell");
    assert_eq!(host.label.as_deref(), Some("Terminal"));
    assert_eq!(host.path, "/tmp");
    assert!(!host.autostart);
    assert_eq!(values.host_terminal[1].name, "autostarted");
    assert!(values.host_terminal[1].autostart);
    assert_eq!(values.daemon.unwrap().token, crate::config::TOKEN_REDACTED);
    assert_eq!(
        manager.sessions.config().await.host_terminals[0].id,
        cfg.host_terminals[0].id
    );
    assert_eq!(
        std::fs::read_to_string(manager.sessions.cfg_path()).unwrap(),
        settings
    );
}

#[tokio::test]
async fn binary_requests_preserve_defaults_and_reject_wrong_media_and_malformed_bytes() {
    let manager = crate::application::test_application(crate::config::Config::default());
    let app = crate::api::router(manager).layer(Extension(crate::credentials::Cap::Root));
    for (mime, body, expected) in [
        (
            "application/json",
            br#"{"name":"test","temp":true}"#.to_vec(),
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
        ),
        (CONTENT_TYPE, vec![0x80], StatusCode::BAD_REQUEST),
        (
            CONTENT_TYPE,
            wire::ProjectPreviewReq {
                name: Some("test".into()),
                temp: Some(true),
            }
            .encode_to_vec(),
            StatusCode::OK,
        ),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/projects/preview")
                    .header(header::CONTENT_TYPE, mime)
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), expected);
    }
    let session: crate::config::SessionCfg = domain(wire::SessionConfig {
        name: Some("agent".into()),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        session.network,
        crate::config::SessionCfg::default().network
    );
    let request: super::super::types::RunReq = domain(wire::RunReq::default()).unwrap();
    assert_eq!(request.kind, crate::config::LibraryItemKind::default());
}

#[test]
fn patches_are_explicit_and_preserve_false_zero_empty_and_escaped_map_keys() {
    let mut values = wire::EditableConfig::default();
    let mut daemon = wire::Daemon::default();
    daemon.usage_items.insert(
        "a.b~c".into(),
        wire::UsageItem {
            poll: false,
            interval_secs: Some(0),
        },
    );
    values.daemon = Some(daemon);
    let patch = config_patch(wire::ConfigPatch {
        values: Some(values),
        paths: vec![
            "daemon.usage_items.a~1b~0c.poll".into(),
            "daemon.usage_items.a~1b~0c.interval_secs".into(),
            "daemon.claude_credentials".into(),
        ],
    })
    .unwrap();
    assert_eq!(
        patch,
        json!({"daemon":{"usage_items":{"a.b~c":{"poll":false,"interval_secs":0}},"claude_credentials":""}})
    );
    for (path, expected) in [
        ("daemon.typo", "unknown config path: daemon.typo"),
        (
            "daemon.usage_items",
            "Choose a config path that identifies one value.",
        ),
        ("session", "This config path is not valid for editing."),
        ("daemon", "This config path is not valid for editing."),
    ] {
        let (_, Proto(error)) = config_patch(wire::ConfigPatch {
            values: Some(wire::EditableConfig {
                daemon: Some(wire::Daemon::default()),
                ..Default::default()
            }),
            paths: vec![path.into()],
        })
        .unwrap_err();
        assert_eq!(error.error, expected, "{path}");
    }
}

#[tokio::test]
async fn settings_patch_persists_bind_and_rotates_token_atomically() {
    let manager = crate::application::test_application(crate::config::Config::default());
    let original = manager.config_authority.read_config().await.clone();
    let app = crate::api::router(manager.clone()).layer(Extension(crate::credentials::Cap::Root));
    for (bind, token, expected) in [
        ("192.168.1.10:7717", "new-root-token", StatusCode::OK),
        ("invalid address", "another-token", StatusCode::BAD_REQUEST),
        ("192.168.1.10:7717", "", StatusCode::BAD_REQUEST),
        // No request header can carry these back.
        ("192.168.1.10:7717", "töken", StatusCode::BAD_REQUEST),
        ("192.168.1.10:7717", "to\nken", StatusCode::BAD_REQUEST),
        ("192.168.1.10:7717", " token", StatusCode::BAD_REQUEST),
    ] {
        let body = wire::ConfigPatch {
            paths: vec!["daemon.bind".into(), "daemon.token".into()],
            values: Some(wire::EditableConfig {
                daemon: Some(wire::Daemon {
                    bind: bind.into(),
                    token: token.into(),
                    ..Default::default()
                }),
                ..Default::default()
            }),
        }
        .encode_to_vec();
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/config/patch")
                    .header(header::CONTENT_TYPE, CONTENT_TYPE)
                    .header(crate::shared::protocol::SESSION_HEADER, "host")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), expected);
        let accepted = manager.config_authority.read_config().await.clone();
        assert_eq!(accepted.daemon.bind, "192.168.1.10:7717");
        assert_eq!(accepted.daemon.token, "new-root-token");
        let saved = crate::config::Config::load(manager.sessions.cfg_path())
            .await
            .unwrap();
        assert_eq!(saved.daemon.bind, accepted.daemon.bind);
        assert_eq!(saved.daemon.token, accepted.daemon.token);
        assert_eq!(
            saved.daemon.claude_credentials,
            original.daemon.claude_credentials
        );
    }
    assert!(
        manager
            .config_authority
            .resolve_cap(Some(&original.daemon.token))
            .await
            .is_none()
    );
    assert!(
        manager
            .config_authority
            .resolve_cap(Some("new-root-token"))
            .await
            .is_some()
    );
}

#[tokio::test]
async fn normalized_errors_keep_response_metadata() {
    use axum::{Router, routing::get};
    let app = Router::new()
        .route(
            "/bad",
            get(|| async {
                (
                    StatusCode::BAD_REQUEST,
                    [("x-error-source", "fixture")],
                    "bad body",
                )
            }),
        )
        .layer(axum::middleware::from_fn(normalize_errors));
    let response = app
        .oneshot(Request::builder().uri("/bad").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(response.headers()["x-error-source"], "fixture");
    assert_eq!(response.headers()[header::CONTENT_TYPE], CONTENT_TYPE);
    let body = axum::body::to_bytes(response.into_body(), 1024)
        .await
        .unwrap();
    assert_eq!(wire::Error::decode(body).unwrap().error, "bad body");
}

#[tokio::test]
async fn root_session_snapshots_continue_during_an_unrelated_lifecycle_transaction() {
    let manager = crate::application::test_application(crate::config::Config {
        sessions: vec![crate::config::SessionCfg {
            name: "pager".into(),
            autostart: false,
            ..Default::default()
        }],
        ..Default::default()
    });
    manager.sessions.sync_from_config().await;
    let app = crate::api::router(manager.clone()).layer(Extension(crate::credentials::Cap::Root));
    let (release, wait) = tokio::sync::oneshot::channel::<()>();
    let transaction = manager
        .sessions
        .session_operation(async { wait.await.unwrap() });
    tokio::pin!(transaction);
    assert!(futures::poll!(transaction.as_mut()).is_pending());
    for path in ["/api/sessions", "/api/sessions/pager"] {
        let response = tokio::time::timeout(
            std::time::Duration::from_secs(20),
            app.clone()
                .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap()),
        )
        .await
        .expect("root snapshot waited on lifecycle I/O")
        .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }
    release.send(()).unwrap();
    transaction.await;
}

#[tokio::test]
async fn browser_pairing_and_revocation_continue_during_a_lifecycle_transaction() {
    let manager = crate::application::test_application(crate::config::Config::default());
    let generation = manager.config_authority.root_generation();
    let app = crate::api::router(manager.clone())
        .layer(Extension(crate::credentials::Cap::Root))
        .layer(Extension(crate::api::RootGeneration(generation)));
    let browsers = &manager.services.browser_sessions;
    let code = browsers.mint(generation).unwrap();
    browsers
        .exchange(generation, "root", &code, "phone")
        .unwrap();
    let id = browsers.list(generation).unwrap()[0].id.clone();

    let (release, wait) = tokio::sync::oneshot::channel::<()>();
    let transaction = manager
        .sessions
        .session_operation(async { wait.await.unwrap() });
    tokio::pin!(transaction);
    assert!(futures::poll!(transaction.as_mut()).is_pending());
    for request in [
        Request::post("/api/web/pair").body(Body::empty()).unwrap(),
        Request::get("/api/web/sessions")
            .body(Body::empty())
            .unwrap(),
        Request::delete(format!("/api/web/sessions/{id}"))
            .body(Body::empty())
            .unwrap(),
    ] {
        let path = request.uri().path().to_owned();
        let response = tokio::time::timeout(
            std::time::Duration::from_secs(20),
            app.clone().oneshot(request),
        )
        .await
        .unwrap_or_else(|_| panic!("{path} waited on the session boundary"))
        .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
    }
    assert!(browsers.list(generation).unwrap().is_empty());
    release.send(()).unwrap();
    transaction.await;
}

#[test]
fn radio_output_patch_preserves_empty_device_and_round_trips_config_view() {
    let mut config = crate::config::Config::default();
    config.daemon.audio_output.backend = crate::config::AudioBackend::Pulse;
    config.daemon.audio_output.device = "headphones".into();
    let Proto(view): Proto<wire::Config> = reply(serde_json::to_value(&config).unwrap()).unwrap();
    let output = view.daemon.unwrap().audio_output.unwrap();
    assert_eq!(output.backend, "pulse");
    assert_eq!(output.device, "headphones");
    let patch = config_patch(wire::ConfigPatch {
        values: Some(wire::EditableConfig {
            daemon: Some(wire::Daemon {
                audio_output: Some(wire::AudioOutputSettings {
                    backend: "auto".into(),
                    device: String::new(),
                }),
                ..Default::default()
            }),
            ..Default::default()
        }),
        paths: vec![
            "daemon.audio_output.backend".into(),
            "daemon.audio_output.device".into(),
        ],
    })
    .unwrap();
    assert_eq!(
        patch,
        json!({"daemon": {"audio_output": {"backend": "auto", "device": ""}}})
    );
}

#[test]
fn project_checks_and_land_policy_survive_the_wire_both_ways() {
    let project = crate::config::ProjectCfg {
        checks: vec![crate::config::CheckCfg {
            name: "client".into(),
            command: "just client-test".into(),
            paths: vec!["web/".into()],
            timeout_s: 900,
            network: true,
        }],
        land: crate::config::LandPolicy {
            require_checks: false,
            require_signed: true,
        },
        ..crate::config::ProjectCfg::at("repo", "/repo")
    };
    let sent: wire::Project = domain(&project).unwrap();
    let decoded = wire::Project::decode(sent.encode_to_vec().as_slice()).unwrap();
    let back: crate::config::ProjectCfg = domain(decoded).unwrap();
    assert_eq!(back.checks, project.checks);
    assert_eq!(back.land, project.land);
    // A request that sends neither gets the defaults: checks required, none set.
    let bare: crate::config::ProjectCfg = domain(wire::Project {
        name: Some("repo".into()),
        ..Default::default()
    })
    .unwrap();
    assert!(bare.checks.is_empty());
    assert_eq!(bare.land, crate::config::LandPolicy::default());
}

/// Send `body` as a request whose upload stalls after its credential was admitted, end the
/// credential with `revoke`, then let the upload finish.
async fn revoked_during_upload(
    app: axum::Router,
    method: &str,
    path: &str,
    body: Vec<u8>,
    revoke: impl AsyncFnOnce(),
) -> StatusCode {
    let (entered, observed) = tokio::sync::oneshot::channel();
    let (release, resume) = tokio::sync::oneshot::channel::<()>();
    let stream = futures::stream::once(async move {
        entered.send(()).unwrap();
        resume.await.unwrap();
        Ok::<_, std::io::Error>(body)
    });
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, CONTENT_TYPE)
        .body(Body::from_stream(stream))
        .unwrap();
    let limit = std::time::Duration::from_secs(20);
    let response = tokio::spawn(app.oneshot(request));
    tokio::time::timeout(limit, observed)
        .await
        .unwrap()
        .unwrap();
    revoke().await;
    release.send(()).unwrap();
    let response = tokio::time::timeout(limit, response).await.unwrap();
    response.unwrap().unwrap().status()
}

/// The router as the credential middleware leaves it for `cap`.
fn admitted(manager: &crate::api::App, cap: crate::credentials::Cap) -> axum::Router {
    let generation = manager.config_authority.root_generation();
    crate::api::router(manager.clone())
        .layer(Extension(cap))
        .layer(Extension(crate::api::RootGeneration(generation)))
}

/// [`revoked_during_upload`] by a newly paired browser that is revoked meanwhile.
async fn browser_revoked_during_upload(
    manager: &crate::api::App,
    method: &str,
    path: &str,
    body: Vec<u8>,
) -> StatusCode {
    use crate::application::browser_sessions::ProofCheck;
    let browsers = &manager.services.browser_sessions;
    let generation = manager.config_authority.root_generation();
    let code = browsers.mint(generation).unwrap();
    let paired = browsers
        .exchange(generation, "root", &code, "phone")
        .unwrap();
    let cookies = [paired.cookie.as_str()];
    let lease = browsers
        .admit(generation, cookies, ProofCheck::Exempt, false)
        .unwrap()
        .lease;
    let app = admitted(manager, crate::credentials::Cap::Browser(lease));
    revoked_during_upload(app, method, path, body, async || {
        let id = browsers.list(generation).unwrap()[0].id.clone();
        browsers.revoke(generation, &id);
    })
    .await
}

/// Each body would be answered otherwise with another status, or start a player.
#[tokio::test]
async fn an_administrative_upload_whose_credential_ends_meanwhile_answers_401() {
    use crate::shared::protocol::routes;
    let manager = crate::application::test_application(crate::config::Config::default());
    let player = wire::RedrawReq::default().encode_to_vec();
    for (method, path, body) in [
        (
            "POST",
            routes::PROFILES,
            wire::CreateProfileReq::default().encode_to_vec(),
        ),
        (
            "PUT",
            "/api/client/preferences/laptop",
            wire::ClientPreferencesUpdate::default().encode_to_vec(),
        ),
        (
            "PUT",
            routes::HOST_AVATAR,
            wire::HostAvatarUpload::default().encode_to_vec(),
        ),
        (
            "POST",
            routes::JUKEBOX_RECOGNIZE,
            wire::RecognizeReq::default().encode_to_vec(),
        ),
        ("POST", routes::NCSPOT, player.clone()),
        ("POST", routes::LIBRESPOT, player),
        (
            "POST",
            routes::FLOW_RUNS_REMOVE,
            wire::RunsRemove::default().encode_to_vec(),
        ),
    ] {
        let status = browser_revoked_during_upload(&manager, method, path, body).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
    }
}

#[tokio::test]
async fn a_file_or_git_change_whose_credential_ends_during_its_upload_changes_nothing() {
    use wire::git_mutation_req::Operation;
    let dir = crate::test_support::fixture("revoked-upload");
    crate::test_support::run_git(&dir, &["init", "-q"]);
    std::fs::write(dir.join("kept"), "text").unwrap();
    let root = dir.display().to_string();
    let kept = dir.join("kept").display().to_string();
    let manager = crate::application::test_application(crate::config::Config {
        projects: vec![crate::config::ProjectCfg::at("repo", root.clone())],
        ..Default::default()
    });
    let file = |path: &str, name: &str| {
        wire::FileReq {
            path: Some(path.into()),
            name: Some(name.into()),
            kind: Some("file".into()),
        }
        .encode_to_vec()
    };
    let requests = [
        ("POST", "/api/files", file(&root, "created")),
        ("PUT", "/api/files", file(&kept, "renamed")),
        ("DELETE", "/api/files", file(&kept, "")),
        (
            "PUT",
            crate::shared::protocol::routes::SAVE_TEXT,
            wire::SaveTextReq {
                root: root.clone(),
                path: kept.clone(),
                original: "text".into(),
                text: "changed".into(),
            }
            .encode_to_vec(),
        ),
        (
            "POST",
            "/api/git",
            wire::GitMutationReq {
                project: "repo".into(),
                worktree: "main".into(),
                expected_root: root.clone(),
                operation: Some(Operation::StageAll(wire::Empty {})),
            }
            .encode_to_vec(),
        ),
        (
            "POST",
            crate::shared::protocol::routes::FILE_ACTION,
            wire::FileActionReq {
                project: Some("repo".into()),
                path: Some(kept.clone()),
                command: Some(format!("touch {root}/acted")),
                host: Some(true),
                ..Default::default()
            }
            .encode_to_vec(),
        ),
    ];
    let unchanged = |what: &str| {
        let mut names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(names, [".git", "kept"], "{what}");
        assert_eq!(std::fs::read(&kept).unwrap(), b"text", "{what}");
        assert!(!dir.join(".git/index").exists(), "{what}");
    };

    // A revoked browser.
    for (method, path, body) in requests.clone() {
        let status = browser_revoked_during_upload(&manager, method, path, body).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
        unchanged(path);
    }

    // A rotated root token.
    let (method, path, body) = requests[0].clone();
    let app = admitted(&manager, crate::credentials::Cap::Root);
    let status = revoked_during_upload(app, method, path, body, async || {
        crate::application::Configuration::new(&manager)
            .patch_config(json!({"daemon": {"token": "rotated-root"}}))
            .await
            .unwrap();
    })
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    unchanged("rotation");
}
