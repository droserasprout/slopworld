//! Font HTTP contracts with a fixed installed font fixture.

use super::*;
use crate::shared::protocol::routes;
use axum::{
    Router,
    body::{Body, to_bytes},
    http::Request,
    middleware,
    routing::get,
};
use tower::ServiceExt;

const FONT: &[u8] = include_bytes!("../../../assets/fonts/clacon2.ttf");

async fn request_get(app: &Router, path: &str) -> Response {
    app.clone()
        .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn catalog_preference_coverage_and_immutable_bytes_share_a_hash() {
    let temp = tempfile::tempdir().unwrap();
    let font = temp.path().join("fixture.ttf");
    fs::write(&font, FONT).unwrap();
    let store = Store::new(temp.path().join("cache"));
    let mut catalog = Catalog::default();
    catalog
        .rebuild_inventory(&store.root, &[font], &[])
        .unwrap();
    let family = catalog.faces[0].family.clone();
    catalog.chains.insert(family.clone(), vec![]);
    *store.state.lock().unwrap() = State {
        catalog,
        checked: Some(Instant::now()),
    };
    let app = Router::new()
        .route(routes::FONT_CATALOG, get(font_catalog))
        .route(routes::FONT_OBJECT, get(font_object))
        .layer(Extension(store.clone()));

    let response = request_get(
        &app,
        &format!(
            "{}?family={}",
            routes::FONT_CATALOG,
            percent_encoding::utf8_percent_encode(&family, percent_encoding::NON_ALPHANUMERIC)
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], PRIVATE_CATALOG);
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let catalog: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let primary = &catalog["faces"][0];
    let hash = crate::digest::sha256_hex(FONT);
    assert_eq!(primary["hash"], hash);
    assert_eq!(primary["family"], family);
    assert_eq!(catalog["families"][0]["family"], family);
    assert!(
        primary["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .any(|range| { range[0].as_u64().unwrap() <= 65 && range[1].as_u64().unwrap() >= 65 })
    );

    let path = format!("{}/{hash}", routes::FONT_CATALOG);
    // A damaged immutable object must be repaired and checked before serving it.
    fs::write(cache::object(&store.root, &hash), b"corrupt").unwrap();
    let response = request_get(&app, &path).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "font/ttf");
    assert_eq!(response.headers()[header::CACHE_CONTROL], IMMUTABLE);
    let etag = response.headers()[header::ETAG].clone();
    assert_eq!(
        to_bytes(response.into_body(), FONT.len()).await.unwrap(),
        FONT
    );

    let conditional = Request::builder()
        .uri(path)
        .header(header::IF_NONE_MATCH, etag.clone())
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(conditional).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(response.headers()[header::ETAG], etag);

    let unknown = format!("{}/{}", routes::FONT_CATALOG, "0".repeat(64));
    assert_eq!(
        request_get(&app, &unknown).await.status(),
        StatusCode::NOT_FOUND
    );
    let malformed = format!("{}/%2e%2e%2ffont", routes::FONT_CATALOG);
    assert_eq!(
        request_get(&app, &malformed).await.status(),
        StatusCode::BAD_REQUEST
    );
    let invalid_family = format!("{}?family=%00", routes::FONT_CATALOG);
    assert_eq!(
        request_get(&app, &invalid_family).await.status(),
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn daemon_requires_authentication_for_catalog_and_objects() {
    let mut config = crate::config::Config::default();
    config.daemon.token = "font-test-root".into();
    let owner = crate::application::test_application(config);
    let app =
        crate::api::router(owner.clone()).layer(middleware::from_fn_with_state(owner, crate::auth));

    for path in [routes::FONT_CATALOG, "/api/fonts/invalid"] {
        assert_eq!(
            request_get(&app, path).await.status(),
            StatusCode::UNAUTHORIZED
        );
    }
    let request = Request::builder()
        .uri("/api/fonts/invalid")
        .header(crate::api::TOKEN_HEADER, "font-test-root")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.oneshot(request).await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
}
