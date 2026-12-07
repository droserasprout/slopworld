use super::*;
use axum::{Router, middleware, routing::get};
use tower::ServiceExt;

fn app() -> Router {
    Router::new()
        .route("/big", get(|| async { "line of text\n".repeat(4096) }))
        .route("/small", get(|| async { "short" }))
        .layer(middleware::from_fn(gzip_remote))
}

async fn fetch(path: &str, peer: &str, encoding: Option<&str>) -> Response {
    let mut req = Request::get(path).body(Body::empty()).unwrap();
    if let Some(encoding) = encoding {
        req.headers_mut().insert(
            header::ACCEPT_ENCODING,
            HeaderValue::from_str(encoding).unwrap(),
        );
    }
    req.extensions_mut()
        .insert(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
    app().oneshot(req).await.unwrap()
}

#[tokio::test]
async fn only_large_replies_to_remote_peers_that_accept_gzip_are_compressed() {
    let reply = fetch("/big", "192.0.2.7:4000", Some("gzip, br")).await;
    assert_eq!(reply.headers()[header::CONTENT_ENCODING], "gzip");
    let packed = axum::body::to_bytes(reply.into_body(), usize::MAX)
        .await
        .unwrap();
    let mut text = String::new();
    std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(&packed[..]), &mut text)
        .unwrap();
    assert_eq!(text, "line of text\n".repeat(4096));
    assert!(packed.len() < text.len() / 10);

    for (path, peer, encoding) in [
        ("/big", "127.0.0.1:4000", Some("gzip")),
        ("/big", "[::ffff:127.0.0.1]:4000", Some("gzip")),
        ("/big", "[::1]:4000", Some("gzip")),
        ("/big", "192.0.2.7:4000", None),
        ("/big", "192.0.2.7:4000", Some("gzip;q=0")),
        ("/small", "192.0.2.7:4000", Some("gzip")),
    ] {
        let reply = fetch(path, peer, encoding).await;
        assert!(
            !reply.headers().contains_key(header::CONTENT_ENCODING),
            "{path} {peer} {encoding:?}"
        );
    }
}
