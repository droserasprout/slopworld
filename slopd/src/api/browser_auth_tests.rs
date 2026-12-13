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
fn token_websockets_refuse_a_rebound_host_whose_origin_matches_it() {
    // DNS rebinding: the attacker's name resolves to loopback, so its page's Origin
    // equals the Host header a token-injecting proxy forwards unchanged.
    let mut headers = HeaderMap::new();
    headers.insert(
        header::HOST,
        HeaderValue::from_static("rebind.attacker.example:1420"),
    );
    assert!(ws_origin_allowed(&headers, false));
    headers.insert(
        header::ORIGIN,
        HeaderValue::from_static("http://rebind.attacker.example:1420"),
    );
    assert!(!ws_origin_allowed(&headers, false));
    headers.insert(
        header::ORIGIN,
        HeaderValue::from_static("https://rebind.attacker.example:1420"),
    );
    assert!(!ws_origin_allowed(&headers, false));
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

#[test]
fn session_cookies_stay_below_the_configured_public_path() {
    let public = parse_public_url("https://example.org/slopworld").unwrap();
    let proxied = parse_origin("https://example.org").unwrap();
    let cookie = session_cookie("n", "t", &proxied, Some(&public));
    assert!(cookie.contains("; Path=/slopworld/;"), "{cookie}");
    assert!(cookie.ends_with("; Secure"), "{cookie}");
    let loopback = parse_origin("http://127.0.0.1:7717").unwrap();
    let cookie = session_cookie("n", "t", &loopback, Some(&public));
    assert!(cookie.contains("; Path=/;"), "{cookie}");
    assert!(!cookie.contains("Secure"), "{cookie}");
    assert!(session_cookie("n", "t", &loopback, None).contains("; Path=/;"));
}

#[test]
fn daemons_on_one_host_name_name_their_cookies_by_port() {
    let name = |host: Option<&'static str>| {
        let mut headers = HeaderMap::new();
        if let Some(host) = host {
            headers.insert(header::HOST, HeaderValue::from_static(host));
        }
        cookie_name(&headers)
    };
    // Native, sidecar and a tunnelled remote share 127.0.0.1 but not a cookie.
    assert_eq!(name(Some("127.0.0.1:7717")), "slopworld_browser_7717");
    assert_eq!(name(Some("127.0.0.1:7718")), "slopworld_browser_7718");
    assert_eq!(name(Some("[::1]:7717")), "slopworld_browser_7717");
    assert_eq!(name(Some("example.org")), "slopworld_browser");
    assert_eq!(name(None), "slopworld_browser");
}

fn fetch_headers(site: Option<&'static str>, dest: Option<&'static str>) -> HeaderMap {
    let mut headers = HeaderMap::new();
    if let Some(site) = site {
        headers.insert(FETCH_SITE, HeaderValue::from_static(site));
    }
    if let Some(dest) = dest {
        headers.insert(FETCH_DEST, HeaderValue::from_static(dest));
        let mode = match dest {
            "empty" | "font" => "cors",
            "document" => "navigate",
            _ => "no-cors",
        };
        headers.insert(FETCH_MODE, HeaderValue::from_static(mode));
    }
    headers
}

fn get(headers: &HeaderMap, path: &str) -> bool {
    fetched_by_client(headers, &Method::GET, path)
}

#[test]
fn cookie_requests_must_come_from_the_clients_own_fetches() {
    let fetch = fetch_headers(Some("same-origin"), Some("empty"));
    for path in ["/api/health", "/api/highlight/themes", "/media/radio/title"] {
        assert!(get(&fetch, path), "{path}");
    }
    for (site, dest) in [
        (Some("same-origin"), Some("image")),
        (Some("same-origin"), Some("document")),
        (Some("same-origin"), Some("audio")),
        (Some("same-site"), Some("empty")),
        (Some("cross-site"), Some("empty")),
        (None, Some("empty")),
        (Some("same-origin"), None),
        (None, None),
    ] {
        assert!(
            !get(&fetch_headers(site, dest), "/api/highlight/themes"),
            "{site:?} {dest:?}"
        );
    }
}

#[test]
fn media_and_font_objects_admit_their_element_loads() {
    let audio = fetch_headers(Some("same-origin"), Some("audio"));
    assert!(get(&audio, "/media/radio"));
    assert!(!get(&audio, "/api/fonts/abc"));
    let font = fetch_headers(Some("same-origin"), Some("font"));
    assert!(get(&font, "/api/fonts/abc"));
    assert!(!get(&font, "/api/fonts"));
    let image = fetch_headers(Some("same-origin"), Some("image"));
    assert!(!get(&image, "/media/radio"));
    assert!(!get(
        &fetch_headers(Some("same-site"), Some("audio")),
        "/media/radio"
    ));
}

#[test]
fn hyperlink_auditing_pings_do_not_pass_as_client_fetches() {
    // `<a ping>` is a same-origin POST with an empty destination but `no-cors` mode.
    let mut ping = fetch_headers(Some("same-origin"), Some("empty"));
    ping.insert(FETCH_MODE, HeaderValue::from_static("no-cors"));
    ping.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/ping"));
    assert!(!fetched_by_client(
        &ping,
        &Method::POST,
        "/api/sessions/x/stop"
    ));
    ping.remove(FETCH_MODE);
    assert!(!fetched_by_client(
        &ping,
        &Method::POST,
        "/api/sessions/x/stop"
    ));
    let mut fetch = fetch_headers(Some("same-origin"), Some("empty"));
    fetch.insert(FETCH_MODE, HeaderValue::from_static("same-origin"));
    assert!(fetched_by_client(
        &fetch,
        &Method::POST,
        "/api/sessions/x/stop"
    ));
}

fn legacy_headers(content_type: Option<&'static str>, referer: Option<&'static str>) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1:7878"));
    if let Some(content_type) = content_type {
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    }
    if let Some(referer) = referer {
        headers.insert(header::REFERER, HeaderValue::from_static(referer));
    }
    headers
}

#[test]
fn browsers_without_fetch_metadata_prove_api_calls_with_the_client_content_type() {
    let api = legacy_headers(Some("application/x-protobuf"), None);
    assert!(get(&api, "/api/health"));
    assert!(get(&api, "/api/fonts"));
    assert!(fetched_by_client(
        &api,
        &Method::POST,
        "/api/sessions/x/stop"
    ));
    for content_type in [
        None,
        Some("text/ping"),
        Some("text/plain"),
        Some("application/x-www-form-urlencoded"),
        Some("multipart/form-data; boundary=x"),
    ] {
        let headers = legacy_headers(content_type, Some("http://127.0.0.1:7878/"));
        assert!(!get(&headers, "/api/health"), "{content_type:?}");
        assert!(
            !fetched_by_client(&headers, &Method::POST, "/api/sessions/x/stop"),
            "{content_type:?}"
        );
    }
    let mut sibling = fetch_headers(Some("same-site"), Some("empty"));
    sibling.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/x-protobuf"),
    );
    assert!(!get(&sibling, "/api/health"));
}

#[test]
fn browsers_without_fetch_metadata_load_media_and_fonts_from_their_own_page() {
    let own = legacy_headers(None, Some("http://127.0.0.1:7878/slopworld/"));
    assert!(get(&own, "/media/radio"));
    assert!(get(&own, "/api/fonts/abc"));
    assert!(fetched_by_client(&own, &Method::HEAD, "/media/radio"));
    assert!(!get(&own, "/api/health"));
    assert!(!get(&own, "/api/fonts"));
    assert!(!fetched_by_client(&own, &Method::POST, "/media/radio"));
    for referer in [
        None,
        Some("http://127.0.0.1:8080/"),
        Some("http://localhost:7878/"),
        Some("https://evil.example/"),
        Some("not a url"),
    ] {
        let headers = legacy_headers(None, referer);
        assert!(!get(&headers, "/media/radio"), "{referer:?}");
        assert!(!get(&headers, "/api/fonts/abc"), "{referer:?}");
    }
}
