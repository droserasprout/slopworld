use super::*;

#[test]
fn bundle_paths_reject_encoded_traversal_and_reserved_routes() {
    assert_eq!(asset_name("/").as_deref(), Some("index.html"));
    assert_eq!(
        asset_name("/assets/index.js").as_deref(),
        Some("assets/index.js")
    );
    for path in [
        "/api/health",
        "/ws",
        "/assets/%2e%2e/config.toml",
        "/assets/a%5Cb.js",
        "/assets//app.js",
    ] {
        assert!(asset_name(path).is_none(), "{path}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_dev_bundle_does_not_follow_assets_outside_its_root() {
    let temp = crate::test_support::fixture("web-bundle");
    let bundle = temp.join("bundle");
    std::fs::create_dir_all(bundle.join("assets")).unwrap();
    std::fs::write(bundle.join("index.html"), "bundle").unwrap();
    std::fs::write(temp.join("private"), "private").unwrap();
    std::os::unix::fs::symlink(temp.join("private"), bundle.join("assets/linked")).unwrap();

    assert_eq!(read_asset(&bundle, "index.html").await.unwrap(), b"bundle");
    assert!(read_asset(&bundle, "assets/linked").await.is_none());
}

fn bundle() -> Bundle {
    Bundle {
        directory: None,
        gzipped: Arc::default(),
    }
}

fn request(pairs: &[(header::HeaderName, &str)]) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for (name, value) in pairs {
        headers.append(name.clone(), HeaderValue::from_str(value).unwrap());
    }
    headers
}

const SCRIPT: &[u8] = &[b'x'; 4096];

#[test]
fn hashed_assets_are_immutable_and_the_page_revalidates() {
    let asset = response(
        &bundle(),
        "assets/index-abc.js",
        Cow::Borrowed(SCRIPT),
        &HeaderMap::new(),
        false,
    );
    assert_eq!(
        asset.headers()[header::CACHE_CONTROL],
        "public, max-age=31536000, immutable"
    );
    let page = response(
        &bundle(),
        "index.html",
        Cow::Borrowed(b"<html>"),
        &HeaderMap::new(),
        false,
    );
    assert_eq!(page.headers()[header::CACHE_CONTROL], "no-cache");
    assert!(page.headers().contains_key(header::ETAG));
    // Only the page refuses framing; scripts need no such header.
    assert_eq!(page.headers()[header::X_FRAME_OPTIONS], "DENY");
    assert!(
        page.headers()[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .contains("frame-ancestors 'none'")
    );
    assert!(!asset.headers().contains_key(header::X_FRAME_OPTIONS));
}

#[test]
fn a_matching_etag_answers_not_modified_and_a_stale_one_gets_the_body() {
    let first = response(
        &bundle(),
        "index.html",
        Cow::Borrowed(b"<html>"),
        &HeaderMap::new(),
        false,
    );
    let etag = first.headers()[header::ETAG].to_str().unwrap().to_owned();

    let fresh = request(&[(header::IF_NONE_MATCH, &format!("\"old\", W/{etag}"))]);
    let reply = response(
        &bundle(),
        "index.html",
        Cow::Borrowed(b"<html>"),
        &fresh,
        false,
    );
    assert_eq!(reply.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(reply.headers()[header::ETAG], etag.as_str());

    let stale = request(&[(header::IF_NONE_MATCH, "\"old\"")]);
    let reply = response(
        &bundle(),
        "index.html",
        Cow::Borrowed(b"<html v2>"),
        &stale,
        false,
    );
    assert_eq!(reply.status(), StatusCode::OK);
}

#[tokio::test]
async fn text_assets_are_gzipped_only_for_clients_that_accept_it() {
    use std::io::Read;

    let state = bundle();
    let gzip = request(&[(header::ACCEPT_ENCODING, "br, gzip;q=0.8")]);
    let reply = response(&state, "assets/a.js", Cow::Borrowed(SCRIPT), &gzip, false);
    assert_eq!(reply.headers()[header::CONTENT_ENCODING], "gzip");
    assert_eq!(reply.headers()[header::VARY], "Accept-Encoding");
    let body = axum::body::to_bytes(reply.into_body(), usize::MAX)
        .await
        .unwrap();
    assert!(body.len() < SCRIPT.len());
    let mut plain = Vec::new();
    flate2::read::GzDecoder::new(&body[..])
        .read_to_end(&mut plain)
        .unwrap();
    assert_eq!(plain, SCRIPT);

    for refused in [
        request(&[]),
        request(&[(header::ACCEPT_ENCODING, "gzip;q=0, br")]),
    ] {
        let reply = response(
            &state,
            "assets/a.js",
            Cow::Borrowed(SCRIPT),
            &refused,
            false,
        );
        assert!(!reply.headers().contains_key(header::CONTENT_ENCODING));
    }
    let image = response(&state, "assets/a.png", Cow::Borrowed(SCRIPT), &gzip, false);
    assert!(!image.headers().contains_key(header::CONTENT_ENCODING));
}
