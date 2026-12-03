use super::*;

#[test]
fn cookie_websockets_require_the_same_origin_and_native_clients_can_omit_it() {
    let mut headers = HeaderMap::new();
    headers.insert(header::HOST, HeaderValue::from_static("localhost:7718"));
    assert!(ws_origin_allowed(&headers, false));
    assert!(!ws_origin_allowed(&headers, true));
    headers.insert(
        header::ORIGIN,
        HeaderValue::from_static("http://localhost:7718"),
    );
    assert!(ws_origin_allowed(&headers, true));
    headers.insert(
        header::ORIGIN,
        HeaderValue::from_static("http://127.0.0.1:7718"),
    );
    assert!(!ws_origin_allowed(&headers, false));
    assert!(!ws_origin_allowed(&headers, true));
}

#[test]
fn malformed_origins_cannot_match_a_loopback_authority() {
    for origin in [
        "null",
        "file://localhost",
        "http://user@localhost",
        "http://localhost/?q=x",
        "http://localhost/#x",
    ] {
        assert!(parse_origin(origin).is_none(), "{origin}");
    }
}
