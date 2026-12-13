use super::*;
use axum::http::HeaderValue;

#[test]
fn errors_keep_the_status_and_put_the_message_in_json() {
    let (status, Proto(body)) = err(StatusCode::BAD_REQUEST, "bad request body");
    let body = serde_json::to_value(body).unwrap();
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body, json!({ "error": "bad request body" }));
}

#[test]
fn presented_token_accepts_only_a_valid_header_value() {
    let mut headers = HeaderMap::new();
    assert_eq!(presented_token(&headers), None);

    headers.insert(TOKEN_HEADER, HeaderValue::from_static("secret"));
    assert_eq!(presented_token(&headers).as_deref(), Some("secret"));

    headers.insert(
        TOKEN_HEADER,
        HeaderValue::from_bytes(&[0xff]).expect("opaque header value"),
    );
    assert_eq!(presented_token(&headers), None);
}

#[test]
fn errors_render_an_anyhow_chain_and_leave_plain_messages_alone() {
    let chained = anyhow::anyhow!("must be one path component").context("invalid worktree name");
    let (_, Proto(body)) = err(StatusCode::BAD_REQUEST, chained);
    assert_eq!(
        body.error,
        "invalid worktree name: must be one path component"
    );
    let io = std::io::Error::other("disk full");
    let (_, Proto(body)) = err(StatusCode::INTERNAL_SERVER_ERROR, io);
    assert_eq!(body.error, "disk full");
}
