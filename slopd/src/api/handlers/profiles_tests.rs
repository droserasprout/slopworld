use super::*;
use crate::credentials::Cap;
use axum::{
    Extension,
    body::{Body, to_bytes},
    http::Request,
};
use prost::Message;
use tower::ServiceExt;

async fn call(
    app: &axum::Router,
    method: &str,
    path: &str,
    body: Vec<u8>,
) -> (StatusCode, Vec<u8>) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", crate::api::protobuf::CONTENT_TYPE)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (status, bytes.to_vec())
}

#[tokio::test]
async fn profiles_are_listed_created_imported_and_deleted() {
    let Some(_) = crate::test_support::isolated_with_env(|command, root| {
        std::fs::create_dir_all(root.join("home/.codex")).unwrap();
        std::fs::write(root.join("home/.codex/config.toml"), "model = 'x'").unwrap();
        command.env("HOME", root.join("home"));
    }) else {
        return;
    };
    let manager = crate::application::test_application(crate::config::Config::default());
    let app = crate::api::router(manager).layer(Extension(Cap::Root));
    let list = || async {
        let (status, bytes) = call(&app, "GET", "/api/profiles", vec![]).await;
        assert_eq!(status, StatusCode::OK);
        wire::ProfilesReply::decode(bytes.as_slice()).unwrap()
    };
    let reply = list().await;
    assert_eq!(reply.default_name, "default");
    assert!(reply.apps.iter().any(|app| app.name == "claude"));
    assert!(reply.apps.iter().any(|app| app.name == "codex"));
    assert!(reply.profiles.is_empty());

    let create = |app: &str, name: &str, from_host| {
        wire::CreateProfileReq {
            app: app.into(),
            name: name.into(),
            from_host,
        }
        .encode_to_vec()
    };
    let (status, _) = call(
        &app,
        "POST",
        "/api/profiles",
        create("codex", "default", true),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    for bad in [
        create("codex", "default", false),
        create("codex", "../x", false),
        create("vim", "a", false),
    ] {
        assert_eq!(
            call(&app, "POST", "/api/profiles", bad).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    let reply = list().await;
    assert_eq!(reply.profiles.len(), 1);
    assert!(
        std::path::Path::new(&reply.profiles[0].path)
            .join(".codex/config.toml")
            .is_file()
    );

    assert_eq!(
        call(&app, "POST", "/api/profiles/codex/default/import", vec![])
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        call(&app, "DELETE", "/api/profiles/codex/default", vec![])
            .await
            .0,
        StatusCode::OK
    );
    assert!(list().await.profiles.is_empty());
    assert_eq!(
        call(&app, "DELETE", "/api/profiles/codex/default", vec![])
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
}

/// A one-shot worker or errand lives only in the live map: its profile still lists it as a
/// user and refuses deletion while it runs.
#[tokio::test]
async fn a_profile_a_running_temporary_worker_mounts_is_in_use_and_not_deleted() {
    let Some(_) = crate::test_support::isolated_with_env(|command, root| {
        std::fs::create_dir_all(root.join("home")).unwrap();
        command.env("HOME", root.join("home"));
    }) else {
        return;
    };
    let manager = crate::application::test_application(crate::config::Config::default());
    let table = crate::presets::table();
    crate::profiles::create(&table, "codex", "work", false).unwrap();
    let worker = crate::config::SessionCfg {
        command: "codex".into(),
        profile: "work".into(),
        ..crate::config::SessionCfg::named("one-shot")
    };
    manager.sessions.register_temporary_worker(&worker).await;
    manager.sessions.mark_running_for_test("one-shot").await;
    let app = crate::api::router(manager).layer(Extension(Cap::Root));

    let (status, bytes) = call(&app, "GET", "/api/profiles", vec![]).await;
    assert_eq!(status, StatusCode::OK);
    let reply = wire::ProfilesReply::decode(bytes.as_slice()).unwrap();
    let work = reply
        .profiles
        .iter()
        .find(|profile| profile.name == "work")
        .unwrap();
    assert_eq!(work.used_by, vec!["one-shot".to_string()]);
    assert_eq!(work.running, vec!["one-shot".to_string()]);

    assert_eq!(
        call(&app, "DELETE", "/api/profiles/codex/work", vec![])
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert!(crate::profiles::dir("codex", "work").unwrap().is_dir());
}
