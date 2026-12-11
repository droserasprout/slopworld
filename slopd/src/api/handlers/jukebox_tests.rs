use super::*;
use crate::{
    credentials::{AgentCredential, Cap, Level},
    shared::protocol::routes,
};
use axum::{
    Extension, Router,
    body::{Body, to_bytes},
    http::Request,
};
use prost::Message;
use serde_json::json;
use tower::ServiceExt;

async fn request(
    app: &Router,
    method: &str,
    path: &str,
    station: Option<&wire::Station>,
) -> (StatusCode, Vec<u8>) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", crate::api::protobuf::CONTENT_TYPE)
                .body(Body::from(
                    station.map(Message::encode_to_vec).unwrap_or_default(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    assert_eq!(
        response.headers()["content-type"],
        crate::api::protobuf::CONTENT_TYPE
    );
    (
        status,
        to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
}

type EventReceiver =
    tokio::sync::broadcast::Receiver<std::sync::Arc<crate::application::EventMessage>>;

#[tokio::test]
async fn mutations_report_reload_failure_and_recover_after_definition_repair() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    crate::test_support::set_env("SLOPD_CONFIG_ROOT", &root);
    let manager = crate::application::test_application_with_socket(
        crate::config::Config::default(),
        format!("jukebox-{}", uuid::Uuid::new_v4()),
    );
    let app = crate::api::router(manager.clone()).layer(Extension(Cap::Root));
    let mut events = manager.services.subscribe();
    let mut station = radio_station();
    create_and_read_preset(&app, &mut events, &station, &root).await;
    assert!(
        !manager
            .services
            .reload_jukebox_if_changed(&manager.sessions, true)
            .await
            .unwrap()
    );

    let broken = root.join("jukebox/broken.toml");
    let path = "/api/jukebox/presets/radio";
    for method in ["PUT", "DELETE"] {
        std::fs::write(&broken, "[invalid").unwrap();
        station.metadata.as_mut().unwrap().name = "Updated Radio".into();
        let (status, bytes) = request(&app, method, path, Some(&station)).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        let error = wire::Error::decode(bytes.as_slice()).unwrap().error;
        assert!(error.contains("saved to disk"), "{error}");
        assert!(error.contains("broken.toml"), "{error}");
        assert_no_preset_event(&mut events);
        assert_eq!(user_stations().len(), 1);
        if method == "PUT" {
            assert_eq!(user_stations()[0].metadata.name, "Radio");
            assert!(
                std::fs::read_to_string(root.join("jukebox/radio.toml"))
                    .unwrap()
                    .contains("Updated Radio")
            );
        } else {
            assert!(!root.join("jukebox/radio.toml").exists());
        }
        manager
            .services
            .reload_jukebox_if_changed(&manager.sessions, true)
            .await
            .unwrap_err();
        std::fs::remove_file(&broken).unwrap();
        assert!(
            manager
                .services
                .reload_jukebox_if_changed(&manager.sessions, true)
                .await
                .unwrap()
        );
        assert_preset_event(&mut events);
        assert!(
            !manager
                .services
                .reload_jukebox_if_changed(&manager.sessions, true)
                .await
                .unwrap()
        );
        if method == "PUT" {
            assert_eq!(user_stations()[0].metadata.name, "Updated Radio");
        } else {
            assert!(user_stations().is_empty());
        }
    }
}

#[tokio::test]
async fn preset_routes_persist_reload_validate_and_protect_stream_urls() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    crate::test_support::set_env("SLOPD_CONFIG_ROOT", &root);
    let manager = crate::application::test_application_with_socket(
        crate::config::Config::default(),
        format!("jukebox-{}", uuid::Uuid::new_v4()),
    );
    let app = crate::api::router(manager.clone()).layer(Extension(Cap::Root));
    let mut events = manager.services.subscribe();
    let path = "/api/jukebox/presets/radio";
    let mut station = radio_station();

    assert_initial_catalog_empty(&app).await;
    assert_scoped_routes_forbidden(
        &manager,
        &station,
        &[
            ("GET", routes::JUKEBOX_PRESETS),
            ("POST", routes::JUKEBOX_PRESETS),
            ("PUT", path),
            ("DELETE", path),
        ],
    )
    .await;
    assert!(!root.join("jukebox/radio.toml").exists());

    let (saved_user_catalog, saved) =
        create_and_read_preset(&app, &mut events, &station, &root).await;
    assert_scoped_edits_preserve_preset(PresetRouteContext {
        manager: &manager,
        app: &app,
        events: &mut events,
        station: &station,
        path,
        root: &root,
        saved_user_catalog: &saved_user_catalog,
        saved: &saved,
    })
    .await;
    assert_invalid_and_failed_writes(&app, &mut events, &station, path, &root, &saved).await;
    update_and_delete_preset(&app, &mut events, &mut station, path, &root).await;
    assert_storage_errors(&app, &station, path, &root).await;
}

/// The live catalog without the built-in stations listed ahead of user definitions.
fn user_stations() -> Vec<crate::jukebox::Station> {
    crate::jukebox::catalog()
        .stations
        .into_iter()
        .filter(|station| station.id != crate::jukebox::OST_STATION)
        .collect()
}

fn radio_station() -> wire::Station {
    serde_json::from_value(json!({
        "id":"radio", "default_rate":96,
        "metadata":{"name":"Radio", "donate":"https://example.org/donate", "title_regex":"(?P<title>.+)"},
        "streams":[{"rate":96,"key":"main","url":"https://example.org/stream"}]
    }))
    .unwrap()
}

async fn assert_initial_catalog_empty(app: &Router) {
    let (status, bytes) = request(app, "GET", routes::JUKEBOX_PRESETS, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        wire::JukeboxCatalog::decode(bytes.as_slice())
            .unwrap()
            .stations
            .is_empty()
    );
}

fn scoped_app(manager: &crate::application::Application, level: Level) -> Router {
    crate::api::router(manager.clone()).layer(Extension(Cap::Scoped(AgentCredential {
        grantor: "agent".into(),
        sessions: ["agent".into()].into(),
        level,
        revoked: Default::default(),
    })))
}

async fn assert_scoped_routes_forbidden(
    manager: &crate::application::Application,
    station: &wire::Station,
    routes: &[(&str, &str)],
) {
    for level in [Level::Ro, Level::Rw] {
        let scoped = scoped_app(manager, level);
        for (method, uri) in routes {
            assert_error(&scoped, method, uri, Some(station), StatusCode::FORBIDDEN).await;
        }
    }
}

async fn assert_error(
    app: &Router,
    method: &str,
    path: &str,
    station: Option<&wire::Station>,
    expected: StatusCode,
) {
    let (status, bytes) = request(app, method, path, station).await;
    assert_eq!(status, expected);
    assert!(
        !wire::Error::decode(bytes.as_slice())
            .unwrap()
            .error
            .is_empty()
    );
}

async fn create_and_read_preset(
    app: &Router,
    events: &mut EventReceiver,
    station: &wire::Station,
    root: &std::path::Path,
) -> (Vec<u8>, Vec<u8>) {
    let (status, bytes) = request(app, "POST", routes::JUKEBOX_PRESETS, Some(station)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(wire::Ack::decode(bytes.as_slice()).unwrap().ok);
    assert!(root.join("jukebox/radio.toml").exists());
    assert_eq!(
        crate::jukebox::catalog().resolve("radio", "main").unwrap(),
        "https://example.org/stream"
    );
    assert_preset_event(events);
    let (_, bytes) = request(app, "GET", routes::JUKEBOX_PRESETS, None).await;
    assert_eq!(
        wire::JukeboxCatalog::decode(bytes.as_slice())
            .unwrap()
            .stations,
        vec![station.clone()]
    );
    let saved = std::fs::read(root.join("jukebox/radio.toml")).unwrap();
    (bytes, saved)
}

struct PresetRouteContext<'a> {
    manager: &'a crate::application::Application,
    app: &'a Router,
    events: &'a mut EventReceiver,
    station: &'a wire::Station,
    path: &'a str,
    root: &'a std::path::Path,
    saved_user_catalog: &'a [u8],
    saved: &'a [u8],
}

async fn assert_scoped_edits_preserve_preset(context: PresetRouteContext<'_>) {
    assert_scoped_routes_forbidden(
        context.manager,
        context.station,
        &[("PUT", context.path), ("DELETE", context.path)],
    )
    .await;
    assert_eq!(
        std::fs::read(context.root.join("jukebox/radio.toml")).unwrap(),
        context.saved
    );
    let (_, bytes) = request(context.app, "GET", routes::JUKEBOX_PRESETS, None).await;
    assert_eq!(bytes, context.saved_user_catalog);
    assert_eq!(
        crate::jukebox::catalog().resolve("radio", "main").unwrap(),
        "https://example.org/stream"
    );
    assert_no_preset_event(context.events);
    let (_, bytes) = request(context.app, "GET", routes::JUKEBOX, None).await;
    let public = wire::JukeboxCatalog::decode(bytes.as_slice()).unwrap();
    assert_eq!(public.stations[0].streams[0].url, "");
}

async fn assert_invalid_and_failed_writes(
    app: &Router,
    events: &mut EventReceiver,
    station: &wire::Station,
    path: &str,
    root: &std::path::Path,
    saved: &[u8],
) {
    for invalid in [
        wire::Station {
            id: "renamed".into(),
            ..station.clone()
        },
        wire::Station {
            streams: vec![],
            ..station.clone()
        },
        wire::Station {
            default_rate: 123,
            ..station.clone()
        },
    ] {
        assert_error(app, "PUT", path, Some(&invalid), StatusCode::BAD_REQUEST).await;
        assert_eq!(
            std::fs::read(root.join("jukebox/radio.toml")).unwrap(),
            saved
        );
        assert_no_preset_event(events);
    }
    {
        let _fault = crate::paths::fail_writes(&root.join("jukebox/radio.toml"));
        assert_error(
            app,
            "PUT",
            path,
            Some(station),
            StatusCode::INTERNAL_SERVER_ERROR,
        )
        .await;
    }
    assert_eq!(
        std::fs::read(root.join("jukebox/radio.toml")).unwrap(),
        saved
    );
    assert_no_preset_event(events);
}

async fn update_and_delete_preset(
    app: &Router,
    events: &mut EventReceiver,
    station: &mut wire::Station,
    path: &str,
    root: &std::path::Path,
) {
    station.metadata = None; // Omitted metadata uses the domain's display-name default.
    station.streams[0].url = "https://example.org/updated-stream".into();
    assert_eq!(
        request(app, "PUT", path, Some(station)).await.0,
        StatusCode::OK
    );
    let (_, bytes) = request(app, "GET", routes::JUKEBOX_PRESETS, None).await;
    let edited = wire::JukeboxCatalog::decode(bytes.as_slice()).unwrap();
    assert_eq!(edited.stations[0].metadata.as_ref().unwrap().name, "radio");
    assert_eq!(
        crate::jukebox::catalog().resolve("radio", "main").unwrap(),
        station.streams[0].url
    );
    assert_preset_event(events);
    assert_eq!(request(app, "DELETE", path, None).await.0, StatusCode::OK);
    assert!(!root.join("jukebox/radio.toml").exists());
    assert!(user_stations().is_empty());
    assert_preset_event(events);
    let (status, bytes) = request(app, "DELETE", path, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(
        wire::Error::decode(bytes.as_slice())
            .unwrap()
            .error
            .contains("unknown jukebox preset")
    );
}

async fn assert_storage_errors(
    app: &Router,
    station: &wire::Station,
    path: &str,
    root: &std::path::Path,
) {
    let blocked_dir = root.join("jukebox");
    std::fs::remove_dir_all(&blocked_dir).unwrap();
    std::fs::write(&blocked_dir, "not a directory").unwrap();
    assert_error(
        app,
        "POST",
        routes::JUKEBOX_PRESETS,
        Some(station),
        StatusCode::INTERNAL_SERVER_ERROR,
    )
    .await;
    assert_error(app, "DELETE", path, None, StatusCode::INTERNAL_SERVER_ERROR).await;
}

fn assert_preset_event(events: &mut EventReceiver) {
    assert!(matches!(
        events.try_recv().unwrap().event(),
        crate::application::Event::Jukebox { .. }
    ));
}

fn assert_no_preset_event(events: &mut EventReceiver) {
    assert!(matches!(
        events.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
}

async fn send(app: &Router, method: &str, path: &str, body: &impl Message) -> (StatusCode, String) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", crate::api::protobuf::CONTENT_TYPE)
                .body(Body::from(body.encode_to_vec()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let error = if status.is_success() {
        String::new()
    } else {
        wire::Error::decode(bytes).unwrap().error
    };
    (status, error)
}

async fn likes(app: &Router) -> wire::JukeboxLikes {
    let (status, bytes) = request(app, "GET", routes::JUKEBOX_LIKES, None).await;
    assert_eq!(status, StatusCode::OK);
    wire::JukeboxLikes::decode(bytes.as_slice()).unwrap()
}

fn like(title: &str) -> wire::JukeboxLike {
    wire::JukeboxLike {
        at: "2026-01-02T03:04:05Z".into(),
        source: "Radio".into(),
        artist: "Artist".into(),
        title: title.into(),
        original_artist: "Original artist".into(),
        original_title: "Original title".into(),
    }
}

#[tokio::test]
async fn likes_routes_append_reject_stale_edits_and_report_storage_failures() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    let manager = crate::application::test_application_with_socket(
        crate::config::Config::default(),
        format!("jukebox-{}", uuid::Uuid::new_v4()),
    );
    let app = crate::api::router(manager).layer(Extension(Cap::Root));
    let path = routes::JUKEBOX_LIKES;

    let empty = likes(&app).await;
    assert!(empty.likes.is_empty() && empty.text.is_empty());
    let document = std::path::PathBuf::from(&empty.path);
    assert!(document.starts_with(&root), "{}", empty.path);

    let (status, error) = send(&app, "POST", path, &like(" \t")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert!(!document.exists(), "a refused like must write nothing");

    for title in ["First", "Second \"quoted\""] {
        assert_eq!(
            send(&app, "POST", path, &like(title)).await.0,
            StatusCode::OK
        );
    }
    let opened = likes(&app).await;
    assert_eq!(opened.likes, [like("Second \"quoted\""), like("First")]);

    // A like added while the editor was open must survive saving the editor.
    assert_eq!(
        send(&app, "POST", path, &like("Third")).await.0,
        StatusCode::OK
    );
    let mut edit = wire::JukeboxLikesEdit {
        text: String::new(),
        original: opened.text,
    };
    let (status, error) = send(&app, "PUT", path, &edit).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(error.contains("Reopen the editor"), "{error}");
    let current = likes(&app).await;
    assert_eq!(current.likes.len(), 3);

    edit.original = current.text;
    assert_eq!(send(&app, "PUT", path, &edit).await.0, StatusCode::OK);
    assert!(likes(&app).await.likes.is_empty());

    std::fs::remove_file(&document).unwrap();
    std::fs::create_dir(&document).unwrap();
    for (method, status) in [
        (
            "POST",
            send(&app, "POST", path, &like("Unwritable")).await.0,
        ),
        ("PUT", send(&app, "PUT", path, &edit).await.0),
        ("GET", request(&app, "GET", path, None).await.0),
    ] {
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{method}");
    }
}

#[tokio::test]
async fn recognition_refuses_unknown_stations_and_streams_before_recording() {
    let Some(_root) = crate::test_support::isolated() else {
        return;
    };
    let manager = crate::application::test_application_with_socket(
        crate::config::Config::default(),
        format!("jukebox-{}", uuid::Uuid::new_v4()),
    );
    let app = crate::api::router(manager).layer(Extension(Cap::Root));
    for (station, stream) in [
        ("missing", "main"),
        (crate::jukebox::OST_STATION, "missing"),
    ] {
        let body = wire::RecognizeReq {
            station: station.into(),
            stream: stream.into(),
        };
        let (status, error) = send(&app, "POST", routes::JUKEBOX_RECOGNIZE, &body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{station}/{stream}");
        assert!(error.contains("no longer available"), "{error}");
    }
}
