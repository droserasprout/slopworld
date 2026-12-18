use super::*;
use crate::config::{Daemon, ProjectCfg, SessionCfg};
use crate::credentials::Level;
use crate::session::SessionRuntime;
use crate::shared::{http_wire, wire};
use axum::body::Body;
use axum::http::Request;
use futures::{SinkExt, StreamExt};
use prost::Message;
use std::time::Duration;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tower::ServiceExt;

fn manager() -> Arc<SessionRuntime> {
    crate::session::test_manager(Config {
        settings: crate::config::Settings {
            daemon: Daemon {
                token: "root-secret".into(),
                ..Default::default()
            },
            ..Default::default()
        },
        sessions: vec![SessionCfg::named("grantor"), SessionCfg::named("target")],
        ..Default::default()
    })
}

fn app(manager: &Arc<SessionRuntime>) -> axum::Router {
    let app = application::Application::from_runtime(manager);
    api::router(app.clone())
        .layer(middleware::from_fn_with_state(app.clone(), auth))
        .layer(middleware::from_fn(api::protobuf::normalize_errors))
        .merge(api::browser_auth::public_routes(app))
}

async fn get(app: &axum::Router, path: &str, token: Option<&str>) -> StatusCode {
    let mut request = Request::builder().uri(path).body(Body::empty()).unwrap();
    if let Some(token) = token {
        request
            .headers_mut()
            .insert(shared::protocol::TOKEN_HEADER, token.parse().unwrap());
    }
    app.clone().oneshot(request).await.unwrap().status()
}

fn event_has_target(event: wire::Event) -> bool {
    event.payload.is_some_and(|payload| match payload {
        wire::event::Payload::Sessions(sessions) => sessions
            .sessions
            .iter()
            .any(|session| session.name == "target"),
        wire::event::Payload::Screen(screen) => screen.name == "target",
        _ => false,
    })
}

fn message_has_target(message: &tokio_tungstenite::tungstenite::Message) -> bool {
    let tokio_tungstenite::tungstenite::Message::Binary(bytes) = message else {
        return false;
    };
    event_has_target(wire::Event::decode(bytes.as_slice()).unwrap())
}

type TestSocket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn connect_socket(address: std::net::SocketAddr, token: &str) -> TestSocket {
    connect_socket_offering(address, token, "slopworld.protobuf.v2")
        .await
        .0
}

async fn connect_socket_offering(
    address: std::net::SocketAddr,
    token: &str,
    protocols: &str,
) -> (TestSocket, Option<String>) {
    let mut request = format!("ws://{address}{}", shared::protocol::WS_PATH)
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert(shared::protocol::TOKEN_HEADER, token.parse().unwrap());
    request
        .headers_mut()
        .insert("sec-websocket-protocol", protocols.parse().unwrap());
    let (socket, response) = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        tokio_tungstenite::connect_async(request),
    )
    .await
    .expect("websocket connection timed out")
    .unwrap();
    let selected = response
        .headers()
        .get("sec-websocket-protocol")
        .map(|value| value.to_str().unwrap().to_owned());
    (socket, selected)
}

async fn serve(manager: &Arc<SessionRuntime>) -> std::net::SocketAddr {
    let app = app(manager);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    address
}

#[tokio::test]
async fn websocket_negotiates_deflate_and_its_snapshot_inflates_in_order() {
    use crate::shared::socket_deflate::{DEFLATE_PROTOCOL, MessageInflater, PROTOCOL};
    use tokio_tungstenite::tungstenite::Message as Ws;
    let manager = manager();
    manager.sync_from_config().await;
    let address = serve(&manager).await;

    let (_plain, selected) = connect_socket_offering(address, "root-secret", PROTOCOL).await;
    assert_eq!(selected.as_deref(), Some(PROTOCOL));

    // Client preference order does not matter; the daemon chooses deflate when offered.
    let (mut socket, selected) = connect_socket_offering(
        address,
        "root-secret",
        "slopworld.protobuf.v2,slopworld.protobuf.v2.deflate",
    )
    .await;
    assert_eq!(selected.as_deref(), Some(DEFLATE_PROTOCOL));
    let mut inflater = MessageInflater::new(32 * 1024 * 1024);
    let (mut wire_bytes, mut event_bytes) = (0, 0);
    loop {
        let message = tokio::time::timeout(std::time::Duration::from_secs(2), socket.next())
            .await
            .expect("initial snapshot timed out")
            .unwrap()
            .unwrap();
        let Ws::Binary(segment) = message else {
            continue;
        };
        let event = inflater.inflate(&segment).expect("segment inflates");
        wire_bytes += segment.len();
        event_bytes += event.len();
        // Audio ends the root snapshot; reaching it proves every earlier segment decoded.
        if matches!(
            wire::Event::decode(event.as_slice()).unwrap().payload,
            Some(wire::event::Payload::Audio(_))
        ) {
            break;
        }
    }
    assert!(wire_bytes < event_bytes, "{wire_bytes} >= {event_bytes}");
}

// A Pong confirms the server consumed earlier commands; drain their replies before revocation.
async fn websocket_boundary<S, E>(socket: &mut S)
where
    S: futures::Stream<Item = Result<tokio_tungstenite::tungstenite::Message, E>>
        + futures::Sink<tokio_tungstenite::tungstenite::Message, Error = E>
        + Unpin,
    E: std::fmt::Debug,
{
    use tokio_tungstenite::tungstenite::Message;
    socket
        .send(Message::Ping(b"boundary".to_vec()))
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            let message = socket.next().await.unwrap().unwrap();
            if matches!(message, Message::Pong(ref bytes) if bytes == b"boundary") {
                break;
            }
            assert!(!matches!(message, Message::Close(_)));
        }
    })
    .await
    .expect("pre-revocation exchange did not complete");
}

async fn await_socket_close<S, E>(socket: &mut S)
where
    S: futures::Stream<Item = Result<tokio_tungstenite::tungstenite::Message, E>> + Unpin,
{
    while let Some(Ok(message)) = socket.next().await {
        if matches!(&message, tokio_tungstenite::tungstenite::Message::Close(_)) {
            break;
        }
        assert!(
            !message_has_target(&message),
            "socket received a replacement session"
        );
    }
}

async fn add_unrelated_sessions(manager: &Arc<SessionRuntime>) -> crate::config::Config {
    let mut cfg = crate::config::Config::clone(&*manager.config().await);
    cfg.sessions
        .extend(["other", "other-owner"].map(SessionCfg::named));
    cfg.projects.push(
        crate::config::ProjectCfg::at("repo", "/tmp").with_id(crate::storage_id::draft_identity()),
    );
    for session in &mut cfg.sessions {
        session.project = "repo".into();
    }
    manager.replace_workspace_fixture(&cfg).await.unwrap();
    manager.sync_from_config().await;
    cfg
}

#[tokio::test]
async fn stalled_scoped_uploads_allow_revocation_and_recheck_authority_on_completion() {
    for level in [Level::Ro, Level::Rw] {
        let manager = manager();
        let token = manager
            .mint_grant("grantor".into(), vec!["target".into()], level)
            .await
            .unwrap();
        let app = app(&manager);
        let (entered, observed) = tokio::sync::oneshot::channel();
        let (release, resume) = tokio::sync::oneshot::channel();
        let stream = futures::stream::once(async move {
            entered.send(()).unwrap();
            resume.await.unwrap();
            Ok::<_, std::io::Error>(
                http_wire::encode_request(
                    "POST",
                    "/api/tasks",
                    serde_json::json!({"to":"target","body":"queued upload"}),
                )
                .unwrap(),
            )
        });
        let request = Request::builder()
            .method("POST")
            .uri(shared::protocol::routes::TASKS)
            .header(shared::protocol::TOKEN_HEADER, &token)
            .header("content-type", http_wire::CONTENT_TYPE)
            .body(Body::from_stream(stream))
            .unwrap();
        let upload = tokio::spawn(app.clone().oneshot(request));
        tokio::time::timeout(std::time::Duration::from_secs(1), observed)
            .await
            .expect("request body was not polled")
            .unwrap();

        tokio::time::timeout(
            std::time::Duration::from_secs(1),
            manager.invalidate_session("grantor"),
        )
        .await
        .expect("stalled upload blocked credential revocation");

        release.send(()).unwrap();
        let response = tokio::time::timeout(std::time::Duration::from_secs(1), upload)
            .await
            .expect("completed upload did not finish")
            .unwrap()
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert!(
            manager
                .task_store()
                .all_tasks_async()
                .await
                .unwrap()
                .is_empty()
        );
    }
}

#[tokio::test]
async fn scoped_uploads_preserve_body_limits_and_accept_valid_json() {
    let manager = manager();
    let token = manager
        .mint_grant("grantor".into(), vec!["target".into()], Level::Ro)
        .await
        .unwrap();
    let app = app(&manager);
    for (body, expected) in [
        (
            vec![0u8; 2 * 1024 * 1024 + 1],
            StatusCode::PAYLOAD_TOO_LARGE,
        ),
        (
            http_wire::encode_request(
                "POST",
                "/api/tasks",
                serde_json::json!({"to":"grantor","body":"valid upload"}),
            )
            .unwrap(),
            StatusCode::OK,
        ),
    ] {
        let request = Request::builder()
            .method("POST")
            .uri(shared::protocol::routes::TASKS)
            .header(shared::protocol::TOKEN_HEADER, &token)
            .header("content-type", http_wire::CONTENT_TYPE)
            .body(Body::from(body))
            .unwrap();
        assert_eq!(
            app.clone().oneshot(request).await.unwrap().status(),
            expected
        );
    }
    assert_eq!(
        manager.task_store().all_tasks_async().await.unwrap().len(),
        1
    );
}

#[tokio::test]
async fn api_auth_requires_the_configured_root_token() {
    let app = app(&manager());

    assert_eq!(
        get(&app, shared::protocol::routes::HEALTH, None).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        get(&app, shared::protocol::routes::HEALTH, Some("wrong")).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        get(&app, shared::protocol::routes::HEALTH, Some("root-secret")).await,
        StatusCode::OK
    );
}

#[tokio::test]
async fn scoped_tokens_reach_shared_routes_but_not_root_routes() {
    let manager = manager();
    let scoped = manager
        .mint_grant("grantor".into(), vec!["target".into()], Level::Ro)
        .await
        .unwrap();
    let app = app(&manager);

    for route in ["/media/radio", "/media/radio/title"] {
        assert_eq!(get(&app, route, None).await, StatusCode::UNAUTHORIZED);
        assert_eq!(get(&app, route, Some(&scoped)).await, StatusCode::FORBIDDEN);
        assert_eq!(
            get(&app, route, Some("root-secret")).await,
            StatusCode::BAD_REQUEST
        );
    }

    assert_eq!(
        get(&app, shared::protocol::routes::HEALTH, Some(&scoped)).await,
        StatusCode::OK
    );
    // Account quota is read-only and agent-readable (SW-235).
    for token in [scoped.as_str(), "root-secret"] {
        assert_eq!(
            get(&app, shared::protocol::routes::USAGE, Some(token)).await,
            StatusCode::OK
        );
    }
    assert_eq!(
        get(&app, shared::protocol::routes::CAPABILITIES, Some(&scoped)).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get(
            &app,
            shared::protocol::routes::CAPABILITIES,
            Some("root-secret")
        )
        .await,
        StatusCode::OK
    );
}

#[tokio::test]
async fn scoped_worker_catalog_is_allowlisted_and_project_scoped() {
    let manager = crate::session::test_manager(Config {
        settings: crate::config::Settings {
            daemon: Daemon {
                token: "root-secret".into(),
                ..Default::default()
            },
            ..Default::default()
        },
        projects: vec![ProjectCfg::at("repo", "/tmp").with_id(crate::storage_id::draft_identity())],
        sessions: vec![SessionCfg {
            name: "caller".into(),
            project: "repo".into(),
            workers: crate::config::WorkerPolicy {
                enabled: true,
                all_templates: false,
                templates: ["review".into()].into(),
                ..Default::default()
            },
            ..Default::default()
        }],
        ..Default::default()
    });
    let template: crate::agent_templates::AgentTemplate =
        serde_json::from_value(serde_json::json!({
            "name": "review",
            "defaults": {"cmd": "echo review"}
        }))
        .unwrap();
    manager
        .application
        .templates
        .create(template)
        .await
        .unwrap();
    let excluded: crate::agent_templates::AgentTemplate =
        serde_json::from_value(serde_json::json!({
            "name": "excluded", "defaults": {"cmd": "echo excluded"}
        }))
        .unwrap();
    manager
        .application
        .templates
        .create(excluded)
        .await
        .unwrap();
    let token = manager
        .mint_grant("caller".into(), vec!["caller".into()], Level::Ro)
        .await
        .unwrap();
    let app = app(&manager);
    let request = Request::builder()
        .uri(shared::protocol::routes::SPAWNABLE_TEMPLATES)
        .header(shared::protocol::TOKEN_HEADER, token)
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let value: serde_json::Value =
        http_wire::decode_response("GET", shared::protocol::routes::SPAWNABLE_TEMPLATES, &body)
            .unwrap();
    assert_eq!(value["project"], "repo");
    let names: Vec<_> = value["templates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|template| template["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["review"]);
}

#[tokio::test]
async fn revoking_a_grant_closes_an_existing_websocket_before_read_or_write() {
    let manager = manager();
    manager.sync_from_config().await;
    let scoped = manager
        .mint_grant("target".into(), vec!["target".into()], Level::Rw)
        .await
        .unwrap();
    let app = app(&manager);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let mut socket = connect_socket(address, &scoped).await;

    let initial = tokio::time::timeout(std::time::Duration::from_secs(1), socket.next())
        .await
        .expect("websocket initial snapshot timed out")
        .expect("websocket closed before its initial snapshot")
        .expect("websocket initial snapshot failed");
    assert!(
        matches!(initial, tokio_tungstenite::tungstenite::Message::Binary(text) if wire::Event::decode(text.as_slice()).unwrap().payload.is_some_and(|p| match p { wire::event::Payload::Sessions(s) => s.sessions.iter().any(|s| s.name == "target"), wire::event::Payload::Screen(s) => s.name == "target", _ => false }))
    );

    socket
        .send(tokio_tungstenite::tungstenite::Message::Binary(
            wire::ClientMessage {
                payload: Some(wire::client_message::Payload::Sub(wire::NameReq {
                    row_delta: None,
                    name: Some("target".into()),
                })),
            }
            .encode_to_vec(),
        ))
        .await
        .unwrap();
    socket
        .send(tokio_tungstenite::tungstenite::Message::Binary(
            wire::ClientMessage {
                payload: Some(wire::client_message::Payload::Keys(wire::KeysReq {
                    name: Some("target".into()),
                    keys: vec!["Enter".into()],
                    ..Default::default()
                })),
            }
            .encode_to_vec(),
        ))
        .await
        .unwrap();

    websocket_boundary(&mut socket).await;

    manager.invalidate_session("target").await;

    manager.emit(crate::application::Event::Sessions {
        sessions: manager.views().await,
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        await_socket_close(&mut socket),
    )
    .await
    .expect("revoked websocket stayed open or published target data");
    assert!(
        socket
            .send(tokio_tungstenite::tungstenite::Message::Binary(
                wire::ClientMessage {
                    payload: Some(wire::client_message::Payload::Sub(wire::NameReq {
                        row_delta: None,
                        name: Some("target".into())
                    }))
                }
                .encode_to_vec()
            ))
            .await
            .is_err()
    );
    assert!(
        socket
            .send(tokio_tungstenite::tungstenite::Message::Binary(
                wire::ClientMessage {
                    payload: Some(wire::client_message::Payload::Keys(wire::KeysReq {
                        name: Some("target".into()),
                        keys: vec!["Enter".into()],
                        ..Default::default()
                    }))
                }
                .encode_to_vec()
            ))
            .await
            .is_err()
    );

    server.abort();
}
#[tokio::test]
async fn disappearing_identities_close_sockets_and_do_not_follow_reused_names() {
    for level in [Level::Ro, Level::Rw] {
        for subject in ["target"] {
            for rename in [false, true] {
                let manager = manager();
                let mut cfg = add_unrelated_sessions(&manager).await;
                let token = manager
                    .mint_grant(
                        "target".into(),
                        vec!["target".into(), "other".into()],
                        level,
                    )
                    .await
                    .unwrap();
                let unrelated = manager
                    .mint_grant("other".into(), vec!["other".into()], level)
                    .await
                    .unwrap();
                let app = app(&manager);
                let rest = app.clone();
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let address = listener.local_addr().unwrap();
                let server = tokio::spawn(async move {
                    axum::serve(listener, app).await.unwrap();
                });
                let mut socket = connect_socket(address, &token).await;
                let initial =
                    tokio::time::timeout(std::time::Duration::from_secs(2), socket.next())
                        .await
                        .expect("initial snapshot timed out")
                        .unwrap()
                        .unwrap();
                assert!(message_has_target(&initial));
                socket
                    .send(tokio_tungstenite::tungstenite::Message::Binary(
                        wire::ClientMessage {
                            payload: Some(wire::client_message::Payload::Sub(wire::NameReq {
                                row_delta: None,
                                name: Some("target".into()),
                            })),
                        }
                        .encode_to_vec(),
                    ))
                    .await
                    .unwrap();

                websocket_boundary(&mut socket).await;

                let old = cfg
                    .sessions
                    .iter()
                    .find(|s| s.name == subject)
                    .unwrap()
                    .clone();
                if rename {
                    let mut renamed = old.clone();
                    renamed.name = "renamed".into();
                    manager.edits().update(subject, renamed).await.unwrap();
                    cfg = crate::config::Config::clone(&*manager.config().await);
                } else {
                    cfg.sessions.retain(|s| s.name != subject);
                    manager.replace_workspace_fixture(&cfg).await.unwrap();
                }
                cfg.sessions.push(SessionCfg::named(subject));
                manager.replace_workspace_fixture(&cfg).await.unwrap();
                tokio::time::timeout(
                    std::time::Duration::from_secs(2),
                    await_socket_close(&mut socket),
                )
                .await
                .expect("invalidated socket stayed connected");
                assert_eq!(
                    get(&rest, "/api/sessions/target", Some(&token)).await,
                    StatusCode::UNAUTHORIZED
                );
                assert_eq!(
                    get(&rest, "/api/sessions/other", Some(&unrelated)).await,
                    StatusCode::OK
                );
                assert_eq!(
                    get(&rest, "/api/sessions/other", Some(&token)).await,
                    StatusCode::UNAUTHORIZED
                );
                server.abort();
            }
        }
    }
}

#[tokio::test]
async fn stalled_root_uploads_reject_rotated_credentials_before_mutation() {
    for path in [
        shared::protocol::routes::CONFIG,
        shared::protocol::routes::TASKS,
        "/api/sessions/target/label",
    ] {
        let manager = manager();
        let app = app(&manager);
        let (entered, observed) = tokio::sync::oneshot::channel();
        let (release, resume) = tokio::sync::oneshot::channel();
        let stream = futures::stream::once(async move {
            entered.send(()).unwrap();
            resume.await.unwrap();
            Ok::<_, std::io::Error>(http_wire::encode_request(
                "PUT", shared::protocol::routes::CONFIG,
                serde_json::json!({"text":"[daemon]\nbind='127.0.0.1:7717'\ntoken='attacker-replacement'\n"}),
            ).unwrap())
        });
        let request = Request::builder()
            .method(if path == shared::protocol::routes::TASKS {
                "POST"
            } else {
                "PUT"
            })
            .uri(path)
            .header(shared::protocol::TOKEN_HEADER, "root-secret")
            .header("content-type", http_wire::CONTENT_TYPE)
            .body(Body::from_stream(stream))
            .unwrap();
        let upload = tokio::spawn(app.oneshot(request));
        tokio::time::timeout(std::time::Duration::from_secs(3), observed)
            .await
            .unwrap()
            .unwrap();
        manager
            .configuration()
            .patch_config(serde_json::json!({"daemon":{"token":"rotated-root"}}))
            .await
            .unwrap();
        // Returning to the original token must not revive previously admitted requests.
        manager
            .configuration()
            .patch_config(serde_json::json!({"daemon":{"token":"root-secret"}}))
            .await
            .unwrap();
        release.send(()).unwrap();
        let response = tokio::time::timeout(std::time::Duration::from_secs(3), upload)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
        assert_eq!(manager.config().await.daemon.token, "root-secret");
        assert!(
            manager
                .task_store()
                .all_tasks_async()
                .await
                .unwrap()
                .is_empty()
        );
    }
}

#[tokio::test]
async fn queued_root_mutation_rechecks_rotation_after_acquiring_boundary() {
    let manager = manager();
    let app = app(&manager);
    let (entered, observed) = tokio::sync::oneshot::channel();
    let stream = futures::stream::once(async move {
        entered.send(()).unwrap();
        Ok::<_, std::io::Error>(http_wire::encode_request(
            "PUT", shared::protocol::routes::CONFIG,
            serde_json::json!({"text":"[daemon]\nbind='127.0.0.1:7717'\ntoken='attacker-replacement'\n"}),
        ).unwrap())
    });
    let request = Request::builder()
        .method("PUT")
        .uri(shared::protocol::routes::CONFIG)
        .header(shared::protocol::TOKEN_HEADER, "root-secret")
        .header("content-type", http_wire::CONTENT_TYPE)
        .body(Body::from_stream(stream))
        .unwrap();
    let (upload,) = manager
        .session_operation(async {
            let upload = tokio::spawn(app.oneshot(request));
            tokio::time::timeout(std::time::Duration::from_secs(3), observed)
                .await
                .unwrap()
                .unwrap();
            manager
                .configuration()
                .patch_config(serde_json::json!({"daemon":{"token":"rotated-root"}}))
                .await
                .unwrap();
            // Hand the running request out before releasing the held boundary.
            (upload,)
        })
        .await;
    let response = tokio::time::timeout(std::time::Duration::from_secs(3), upload)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(manager.config().await.daemon.token, "rotated-root");
}

#[path = "radio_relay_tests.rs"]
mod radio_relay;

fn fetch_mode(destination: &str) -> &'static str {
    match destination {
        "document" => "navigate",
        "empty" => "cors",
        _ => "no-cors",
    }
}

/// Follow-ups need the root generation `auth` attaches; without it this is 401, not 404.
async fn assert_browser_followups_are_admitted_as_root(
    app: &axum::Router,
    address: std::net::SocketAddr,
    origin: &str,
    cookie: &str,
    proof: &str,
) {
    use axum::http::header;
    let followup = Request::post("/api/tasks/missing/followup")
        .header(header::COOKIE, cookie)
        .header(crate::shared::protocol::BROWSER_PROOF_HEADER, proof)
        .header(header::HOST, address.to_string())
        .header(header::ORIGIN, origin)
        .header("sec-fetch-site", "same-origin")
        .header("sec-fetch-dest", "empty")
        .header("sec-fetch-mode", fetch_mode("empty"))
        .header(crate::shared::protocol::SESSION_HEADER, crate::tasks::HOST)
        .header(header::CONTENT_TYPE, "application/x-protobuf")
        .body(Body::from(
            wire::WorkerFollowupReq {
                body: "hello".into(),
            }
            .encode_to_vec(),
        ))
        .unwrap();
    assert_eq!(
        app.clone().oneshot(followup).await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    // A paired browser may list (and revoke) sessions, but only the bearer enrols more.
    for (request, expected) in [
        (Request::get("/api/web/sessions"), StatusCode::OK),
        (Request::post("/api/web/pair"), StatusCode::FORBIDDEN),
    ] {
        let request = request
            .header(header::COOKIE, cookie)
            .header(crate::shared::protocol::BROWSER_PROOF_HEADER, proof)
            .header(header::HOST, address.to_string())
            .header(header::ORIGIN, origin)
            .header("sec-fetch-site", "same-origin")
            .header("sec-fetch-dest", "empty")
            .header("sec-fetch-mode", fetch_mode("empty"))
            .header(header::CONTENT_TYPE, "application/x-protobuf")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(request).await.unwrap().status(),
            expected
        );
    }
}

/// A cookie harvested on another port comes without the proof, or with a guess.
async fn assert_cookie_needs_its_proof(
    app: &axum::Router,
    proven: impl Fn() -> Request<Body>,
    cookie: &str,
) {
    for stolen in [None, Some("guess"), Some(cookie)] {
        let mut request = proven();
        request
            .headers_mut()
            .remove(crate::shared::protocol::BROWSER_PROOF_HEADER);
        if let Some(stolen) = stolen {
            request.headers_mut().insert(
                crate::shared::protocol::BROWSER_PROOF_HEADER,
                stolen.parse().unwrap(),
            );
        }
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{stolen:?}");
        assert_eq!(
            refusal_reason(response).await,
            "browser-proof-missing",
            "{stolen:?}"
        );
    }
}

/// The reason code a browser's 401 carries in its `Error` body.
async fn refusal_reason(response: axum::response::Response) -> String {
    let body = axum::body::to_bytes(response.into_body(), 1024)
        .await
        .unwrap();
    wire::Error::decode(body).unwrap().error
}

/// Another daemon's cookie on this host name, or values a sibling port planted with a
/// longer path (listed first), neither hide this daemon's cookie nor stand in for it.
async fn assert_sibling_cookies_neither_shadow_nor_admit(
    app: &axum::Router,
    proven: impl Fn() -> Request<Body>,
    cookie: &str,
) {
    use axum::http::header;
    let (name, token) = cookie.split_once('=').unwrap();
    assert!(name.starts_with("slopworld_browser_"), "{name}");
    let with_cookies = |cookies: String| {
        let mut request = proven();
        request
            .headers_mut()
            .insert(header::COOKIE, cookies.parse().unwrap());
        request
    };
    let shadowed = with_cookies(format!(
        "{name}=planted; slopworld_browser_1=other; {cookie}; slopworld_browser={token}x"
    ));
    assert_eq!(
        app.clone().oneshot(shadowed).await.unwrap().status(),
        StatusCode::OK
    );
    // This daemon reads only its own name, even when the value is right.
    let renamed = with_cookies(format!(
        "slopworld_browser_1={token}; slopworld_browser={token}"
    ));
    assert_eq!(
        app.clone().oneshot(renamed).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
}

/// A lease past half its TTL renews on a request that carries the origin, and the
/// response re-issues the same cookie with a fresh lifetime.
async fn assert_renewal_reissues_the_cookie(
    app: &axum::Router,
    browsers: &crate::application::browser_sessions::BrowserSessions,
    origin: &str,
    proven: impl Fn() -> Request<Body>,
    cookie: &str,
) {
    use axum::http::header;
    let ttl = crate::application::browser_sessions::SESSION_TTL;
    let fresh = app.clone().oneshot(proven()).await.unwrap();
    assert!(!fresh.headers().contains_key(header::SET_COOKIE));
    browsers.age(ttl / 2 + std::time::Duration::from_secs(60));
    // No origin, no path for the cookie: the lease is left as it is.
    let unrenewed = app.clone().oneshot(proven()).await.unwrap();
    assert_eq!(unrenewed.status(), StatusCode::OK);
    assert!(!unrenewed.headers().contains_key(header::SET_COOKIE));
    let mut request = proven();
    request
        .headers_mut()
        .insert(header::ORIGIN, origin.parse().unwrap());
    let renewed = app.clone().oneshot(request).await.unwrap();
    assert_eq!(renewed.status(), StatusCode::OK);
    let set_cookie = renewed.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(
        set_cookie.starts_with(&format!("{cookie}; Path=/;")),
        "{set_cookie}"
    );
    assert!(
        set_cookie.contains(&format!("Max-Age={}", ttl.as_secs())),
        "{set_cookie}"
    );
    let again = app.clone().oneshot(proven()).await.unwrap();
    assert!(!again.headers().contains_key(header::SET_COOKIE));
}

/// A browser's socket upgrade; the proof travels as a subprotocol.
fn browser_upgrade(
    url: &str,
    origin: &str,
    cookie: &str,
    proof: Option<&str>,
) -> tokio_tungstenite::tungstenite::handshake::client::Request {
    use axum::http::header;
    let protocols = match proof {
        Some(proof) => format!(
            "slopworld.protobuf.v2, {}.{proof}",
            crate::shared::protocol::BROWSER_PROOF_HEADER
        ),
        None => "slopworld.protobuf.v2".to_owned(),
    };
    let mut request = url.into_client_request().unwrap();
    let headers = request.headers_mut();
    headers.insert(header::ORIGIN, origin.parse().unwrap());
    headers.insert(header::COOKIE, cookie.parse().unwrap());
    headers.insert("sec-websocket-protocol", protocols.parse().unwrap());
    request
}

#[tokio::test]
async fn pairing_authenticates_http_and_same_origin_sockets_until_revoked() {
    use axum::http::header;
    let manager = manager();
    let owner = application::Application::from_runtime(&manager);
    let generation = owner.config_authority.root_generation();
    let browsers = &owner.services.browser_sessions;
    let code = browsers.mint(generation).unwrap();
    let app = app(&manager);
    let address = serve(&manager).await;
    let origin = format!("http://{address}");

    let exchange = || {
        Request::post("/pair/exchange")
            .header(header::HOST, address.to_string())
            .header(header::ORIGIN, &origin)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(format!("code={code}")))
            .unwrap()
    };
    let paired = app.clone().oneshot(exchange()).await.unwrap();
    assert_eq!(paired.status(), StatusCode::OK);
    let set_cookie = paired.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(set_cookie.contains("; HttpOnly; SameSite=Strict;"));
    let cookie = set_cookie.split(';').next().unwrap().to_owned();
    // The body is the origin-bound proof; the cookie alone no longer opens the API.
    let proof = axum::body::to_bytes(paired.into_body(), 1024)
        .await
        .unwrap();
    let proof = String::from_utf8(proof.to_vec()).unwrap();
    assert!(!proof.is_empty() && !cookie.contains(&proof));
    assert_eq!(
        app.clone().oneshot(exchange()).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );

    let cookie_get = |path: &str, destination: &str| {
        Request::get(path)
            .header(header::HOST, address.to_string())
            .header(header::COOKIE, &cookie)
            .header(crate::shared::protocol::BROWSER_PROOF_HEADER, &proof)
            .header("sec-fetch-site", "same-origin")
            .header("sec-fetch-dest", destination)
            .header("sec-fetch-mode", fetch_mode(destination))
            .body(Body::empty())
            .unwrap()
    };
    let health = || cookie_get("/api/health", "empty");
    assert_eq!(
        app.clone().oneshot(health()).await.unwrap().status(),
        StatusCode::OK
    );
    assert_cookie_needs_its_proof(&app, health, &cookie).await;
    assert_sibling_cookies_neither_shadow_nor_admit(&app, health, &cookie).await;
    assert_renewal_reissues_the_cookie(&app, browsers, &origin, health, &cookie).await;
    for destination in ["image", "document"] {
        assert_eq!(
            app.clone()
                .oneshot(cookie_get("/api/browse?path=/", destination))
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED,
            "{destination}"
        );
    }

    let upgrade = |origin: &str, proof: Option<&str>| {
        browser_upgrade(&format!("ws://{address}/ws"), origin, &cookie, proof)
    };
    let unproven = tokio_tungstenite::connect_async(upgrade(&origin, None)).await;
    assert!(
        matches!(unproven, Err(tokio_tungstenite::tungstenite::Error::Http(response))
        if response.status() == StatusCode::UNAUTHORIZED)
    );
    let cross =
        tokio_tungstenite::connect_async(upgrade("https://example.invalid", Some(&proof))).await;
    assert!(
        matches!(cross, Err(tokio_tungstenite::tungstenite::Error::Http(response))
        if response.status() == StatusCode::FORBIDDEN)
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(upgrade(&origin, Some(&proof)))
        .await
        .unwrap();
    assert!(socket.next().await.unwrap().unwrap().is_binary());

    assert_browser_followups_are_admitted_as_root(&app, address, &origin, &cookie, &proof).await;

    let sessions = browsers.list(generation).unwrap();
    assert_eq!(
        browsers.revoke(generation, &sessions.first().unwrap().id),
        crate::application::browser_sessions::Revocation::Revoked
    );
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while let Some(Ok(message)) = socket.next().await {
            if message.is_close() {
                break;
            }
        }
    })
    .await
    .unwrap();
    let ended = app.oneshot(health()).await.unwrap();
    assert_eq!(ended.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(refusal_reason(ended).await, "browser-session-ended");
}

/// A request that never completes held graceful shutdown until systemd's SIGKILL (SW-148).
#[tokio::test]
async fn shutdown_gives_up_on_a_request_that_never_finishes() {
    let entered = Arc::new(tokio::sync::Notify::new());
    let app = axum::Router::new()
        .route(
            "/stuck",
            axum::routing::get({
                let entered = entered.clone();
                move || async move {
                    entered.notify_one();
                    std::future::pending::<()>().await;
                }
            }),
        )
        .layer(middleware::from_fn(request_timing::track));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (signal, signalled) = tokio::sync::oneshot::channel::<()>();
    let (stopping, stopped) = tokio::sync::oneshot::channel();
    let serving = axum::serve(listener, app).with_graceful_shutdown(async move {
        signalled.await.unwrap();
        stopping.send(()).unwrap();
    });
    let server = tokio::spawn(drained(
        std::future::IntoFuture::into_future(serving),
        stopped,
        Duration::from_millis(200),
    ));

    let mut client = tokio::net::TcpStream::connect(address).await.unwrap();
    tokio::io::AsyncWriteExt::write_all(&mut client, b"GET /stuck HTTP/1.1\r\nHost: x\r\n\r\n")
        .await
        .unwrap();
    entered.notified().await;
    assert!(
        request_timing::in_flight()
            .iter()
            .any(|request| request.starts_with("GET /stuck ")),
        "{:?}",
        request_timing::in_flight()
    );

    signal.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .expect("shutdown waited for the stuck request")
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn serving_that_ends_first_returns_its_own_result() {
    let (_stopping, stopped) = tokio::sync::oneshot::channel();
    let result = drained(
        async { Err(std::io::Error::other("listener failed")) },
        stopped,
        Duration::from_secs(5),
    )
    .await;
    assert_eq!(result.unwrap_err().to_string(), "listener failed");
}

/// The deadline starts only once shutdown began; a dropped signal sender is not shutdown.
#[tokio::test]
async fn the_drain_deadline_waits_for_shutdown_to_begin() {
    let (stopping, stopped) = tokio::sync::oneshot::channel::<()>();
    drop(stopping);
    let waiting = drained(std::future::pending(), stopped, Duration::from_millis(10));
    tokio::time::timeout(Duration::from_millis(300), waiting)
        .await
        .expect_err("ended without shutdown");
}

#[tokio::test]
async fn a_panicked_or_finished_loop_stops_the_daemon_and_an_aborted_one_does_not() {
    let (ended, mut ended_loops) = tokio::sync::mpsc::unbounded_channel();
    let report = move |name| ended.send(name).unwrap();
    watch_loop(
        "panicking",
        tokio::spawn(async { panic!("loop fault") }),
        report.clone(),
    );
    assert_eq!(ended_loops.recv().await, Some("panicking"));
    watch_loop("returning", tokio::spawn(async {}), report.clone());
    assert_eq!(ended_loops.recv().await, Some("returning"));

    let aborted = watch_loop("aborted", tokio::spawn(std::future::pending()), report);
    aborted.abort();
    // The watcher holds the last sender; it ends without reporting the cancelled loop.
    assert_eq!(ended_loops.recv().await, None);

    let (fault, faults) = tokio::sync::mpsc::unbounded_channel();
    let signals = ShutdownSignals {
        interrupt: None,
        terminate: None,
    };
    let stop = Stop::new(faults, signals);
    fault.send("the maintenance loop stopped").unwrap();
    stop.requested().await;
    let outcome = stop.outcome().unwrap_err().to_string();
    assert!(
        outcome.starts_with("the maintenance loop stopped"),
        "{outcome}"
    );
}
