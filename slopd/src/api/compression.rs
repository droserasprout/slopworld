//! Gzip for the routes that return whole files and listings, which a remote client would
//! otherwise pull at full size. Loopback peers get the body as is: there the transfer is
//! free and the CPU is not. A reverse proxy on the same host is a loopback peer; it owns
//! its own compression.
use axum::body::Body;
use axum::extract::{ConnectInfo, Request};
use axum::http::{HeaderValue, header};
use axum::middleware::Next;
use axum::response::Response;
use std::io::Write;
use std::net::SocketAddr;

/// Smaller replies gain too little to pay for a round of compression.
const MIN_BYTES: usize = 16 * 1024;
/// Text replies are at most the 8 MiB read limit plus framing; anything larger passes as is.
const MAX_BYTES: usize = 16 * 1024 * 1024;

pub(crate) async fn gzip_remote(req: Request, next: Next) -> Response {
    let wanted = super::web_bundle::accepts_gzip(req.headers())
        && req
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .is_some_and(|ConnectInfo(peer)| !peer.ip().to_canonical().is_loopback());
    let response = next.run(req).await;
    if !wanted || response.headers().contains_key(header::CONTENT_ENCODING) {
        return response;
    }
    // Only buffered replies of a known size: a stream passes through untouched.
    let size = axum::body::HttpBody::size_hint(response.body()).exact();
    if !size.is_some_and(|size| (MIN_BYTES as u64..=MAX_BYTES as u64).contains(&size)) {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, MAX_BYTES).await else {
        parts.status = axum::http::StatusCode::INTERNAL_SERVER_ERROR;
        return Response::from_parts(parts, Body::empty());
    };
    let raw = bytes.clone();
    let packed = tokio::task::spawn_blocking(move || {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(&raw)?;
        encoder.finish()
    })
    .await;
    let Ok(Ok(packed)) = packed else {
        return Response::from_parts(parts, Body::from(bytes));
    };
    parts.headers.remove(header::CONTENT_LENGTH);
    parts
        .headers
        .insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    parts
        .headers
        .append(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    Response::from_parts(parts, Body::from(packed))
}

#[cfg(test)]
#[path = "compression_tests.rs"]
mod tests;
