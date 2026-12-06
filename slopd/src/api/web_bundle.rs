//! Public client bundle delivery. API and socket routes retain their own admission.
//!
//! Vite names everything under `assets/` by content hash, so those files are cached
//! as immutable; `index.html` revalidates by ETag. Text assets are gzipped once per
//! content version and kept for the process lifetime.

use std::borrow::Cow;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use percent_encoding::percent_decode_str;
use sha2::{Digest, Sha256};

include!(concat!(env!("OUT_DIR"), "/web_bundle.rs"));

/// Gzipped bodies keyed by ETag; a dev bundle that changes often is cleared past this.
const GZIP_CACHE_LIMIT: usize = 64;
/// Bodies below this size go out as is: gzip framing would outweigh the saving.
const GZIP_MIN_BYTES: usize = 1024;

#[derive(Clone)]
struct Bundle {
    directory: Option<Arc<PathBuf>>,
    gzipped: Arc<Mutex<HashMap<String, Bytes>>>,
}

pub(crate) fn router() -> Router {
    let directory = std::env::var_os("SLOPD_WEB_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            cfg!(debug_assertions)
                .then(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../web/dist"))
        });
    Router::new()
        .route("/", get(asset))
        .route("/index.html", get(asset))
        .route("/assets/*path", get(asset))
        .with_state(Bundle {
            directory: directory.map(Arc::new),
            gzipped: Arc::default(),
        })
}

async fn asset(State(bundle): State<Bundle>, request: Request) -> Response {
    let Some(name) = asset_name(request.uri().path()) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let bytes: Cow<'static, [u8]> = if let Some(directory) = &bundle.directory {
        match read_asset(directory, &name).await {
            Some(bytes) => Cow::Owned(bytes),
            None => return StatusCode::NOT_FOUND.into_response(),
        }
    } else if let Some((_, bytes)) = EMBEDDED.iter().find(|(path, _)| *path == name) {
        Cow::Borrowed(*bytes)
    } else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let head = request.method() == Method::HEAD;
    response(&bundle, &name, bytes, request.headers(), head)
}

fn asset_name(path: &str) -> Option<String> {
    if path == "/" {
        return Some("index.html".into());
    }
    let name = percent_decode_str(path.strip_prefix('/')?)
        .decode_utf8()
        .ok()?;
    if name != "index.html" && !name.starts_with("assets/") {
        return None;
    }
    (!name.contains('\\')
        && name
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
        && Path::new(name.as_ref())
            .components()
            .all(|part| matches!(part, Component::Normal(_))))
    .then(|| name.into_owned())
}

async fn read_asset(directory: &Path, name: &str) -> Option<Vec<u8>> {
    let root = tokio::fs::canonicalize(directory).await.ok()?;
    let file = tokio::fs::canonicalize(root.join(name)).await.ok()?;
    if !file.starts_with(&root) || !tokio::fs::metadata(&file).await.ok()?.is_file() {
        return None;
    }
    tokio::fs::read(file).await.ok()
}

fn response(
    bundle: &Bundle,
    name: &str,
    bytes: Cow<'static, [u8]>,
    request: &HeaderMap,
    head: bool,
) -> Response {
    let content_type = content_type(name);
    let etag = etag(&bytes);
    let cache_control = if name.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(cache_control),
    );
    headers.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    if content_type.starts_with("text/html") {
        // Cookies ignore ports, so a page on another loopback port is same-site and
        // could frame the signed-in app for clickjacking. The pairing page does the same.
        headers.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("frame-ancestors 'none'; object-src 'none'"),
        );
        headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    }
    if let Ok(value) = HeaderValue::from_str(&etag) {
        headers.insert(header::ETAG, value);
    }
    if if_none_match(request, &etag) {
        return (StatusCode::NOT_MODIFIED, headers).into_response();
    }
    let gzip =
        (compressible(content_type) && bytes.len() >= GZIP_MIN_BYTES && accepts_gzip(request))
            .then(|| gzipped(bundle, &etag, &bytes))
            .flatten();
    if gzip.is_some() {
        headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    }
    if head {
        return (headers, Body::empty()).into_response();
    }
    let body = gzip.map_or_else(|| Body::from(bytes), Body::from);
    (headers, body).into_response()
}

fn content_type(name: &str) -> &'static str {
    match Path::new(name).extension().and_then(|value| value.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json" | "map") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("woff2") => "font/woff2",
        Some("wasm") => "application/wasm",
        _ => "application/octet-stream",
    }
}

fn etag(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let hex: String = digest
        .iter()
        .take(12)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("\"{hex}\"")
}

fn if_none_match(request: &HeaderMap, etag: &str) -> bool {
    request
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(|tag| tag.trim().trim_start_matches("W/"))
        .any(|tag| tag == "*" || tag == etag)
}

fn compressible(content_type: &str) -> bool {
    content_type.starts_with("text/")
        || matches!(
            content_type,
            "application/json" | "image/svg+xml" | "application/wasm"
        )
}

fn accepts_gzip(request: &HeaderMap) -> bool {
    request
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|coding| {
            let mut parts = coding.split(';').map(str::trim);
            let name = parts.next().unwrap_or_default();
            let refused = parts.any(|param| {
                param
                    .strip_prefix("q=")
                    .and_then(|q| q.parse::<f32>().ok())
                    .is_some_and(|q| q <= 0.0)
            });
            (name.eq_ignore_ascii_case("gzip") || name == "*") && !refused
        })
}

fn gzipped(bundle: &Bundle, etag: &str, bytes: &[u8]) -> Option<Bytes> {
    if let Some(body) = bundle.gzipped.lock().ok()?.get(etag) {
        return Some(body.clone());
    }
    // Compress outside the lock; two first requests may both compress, which is harmless.
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    encoder.write_all(bytes).ok()?;
    let body = Bytes::from(encoder.finish().ok()?);
    let mut cache = bundle.gzipped.lock().ok()?;
    if cache.len() >= GZIP_CACHE_LIMIT {
        cache.clear();
    }
    cache.insert(etag.to_owned(), body.clone());
    Some(body)
}

#[cfg(test)]
#[path = "web_bundle_tests.rs"]
mod tests;
