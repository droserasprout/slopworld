//! The editor's save route accepts a body as large as the files the reader opens for editing.
use crate::shared::{http_wire, protocol::TOKEN_HEADER, wire};
use axum::{
    body::Body,
    http::{Request, StatusCode},
    middleware,
};
use prost::Message;
use tower::ServiceExt;

#[tokio::test]
async fn saving_a_file_over_one_mebibyte_reaches_the_editor() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let owner = crate::application::test_application(crate::config::Config::default());
    let app = super::router(owner.clone())
        .layer(middleware::from_fn_with_state(owner, crate::auth))
        .layer(middleware::from_fn(super::protobuf::normalize_errors));
    let fixture = crate::test_support::fixture("save-large");
    let file = fixture.join("large.txt");
    let original = "x".repeat(1_500_000);
    std::fs::write(&file, &original).unwrap();
    let text = format!("{original}y");

    // `original` and `text` together are about 3 MB, past Axum's 2 MB default.
    let body = wire::SaveTextReq {
        root: fixture.to_str().unwrap().into(),
        path: file.to_str().unwrap().into(),
        original,
        text: text.clone(),
    }
    .encode_to_vec();
    let request = Request::builder()
        .method("PUT")
        .uri(crate::shared::protocol::routes::SAVE_TEXT)
        .header(TOKEN_HEADER, "test-root-token")
        .header("content-type", http_wire::CONTENT_TYPE)
        .body(Body::from(body))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(
        status,
        StatusCode::OK,
        "{:?}",
        wire::Error::decode(bytes.as_ref())
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
}
