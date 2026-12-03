//! Public client bundle delivery. API and socket routes retain their own admission.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use percent_encoding::percent_decode_str;

include!(concat!(env!("OUT_DIR"), "/web_bundle.rs"));

#[derive(Clone)]
struct Bundle {
    directory: Option<Arc<PathBuf>>,
}

pub(crate) fn router() -> Router {
    let directory = std::env::var_os("SLOPD_WEB_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            cfg!(debug_assertions)
                .then(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../slopweb-next/dist"))
        });
    Router::new()
        .route("/", get(asset))
        .route("/index.html", get(asset))
        .route("/assets/*path", get(asset))
        .with_state(Bundle {
            directory: directory.map(Arc::new),
        })
}

async fn asset(State(bundle): State<Bundle>, request: Request) -> Response {
    let Some(name) = asset_name(request.uri().path()) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let bytes = if let Some(directory) = &bundle.directory {
        match read_asset(directory, &name).await {
            Some(bytes) => axum::body::Body::from(bytes),
            None => return StatusCode::NOT_FOUND.into_response(),
        }
    } else if let Some((_, bytes)) = EMBEDDED.iter().find(|(path, _)| *path == name) {
        axum::body::Body::from(*bytes)
    } else {
        return StatusCode::NOT_FOUND.into_response();
    };
    response(&name, bytes, request.method() == Method::HEAD)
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

fn response(name: &str, body: axum::body::Body, head: bool) -> Response {
    let content_type = match Path::new(name).extension().and_then(|value| value.to_str()) {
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
    };
    let headers = [
        (header::CONTENT_TYPE, content_type),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CACHE_CONTROL, "no-cache"),
    ];
    (
        headers,
        if head {
            axum::body::Body::empty()
        } else {
            body
        },
    )
        .into_response()
}

#[cfg(test)]
#[path = "web_bundle_tests.rs"]
mod tests;
