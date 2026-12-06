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

#[test]
fn a_public_url_may_name_a_path_and_admits_only_its_origin() {
    let url = parse_public_url("https://example.org/slopworld").unwrap();
    assert_eq!(url.as_str(), "https://example.org/slopworld/");
    assert_eq!(
        parse_origin(&url.origin().ascii_serialization())
            .unwrap()
            .as_str(),
        "https://example.org/"
    );
    assert_eq!(
        parse_public_url("http://127.0.0.1:7717").unwrap().as_str(),
        "http://127.0.0.1:7717/"
    );
    for refused in [
        "http://example.org/",
        "https://user@example.org/",
        "https://example.org/?q=x",
        "https://example.org/#x",
        "file:///slopworld",
    ] {
        assert!(parse_public_url(refused).is_none(), "{refused}");
    }
}
