//! Root-authenticated, non-Protobuf media responses. The station catalog owns upstream URLs.

use super::App;
use crate::audio::relay::OpenError;
use crate::credentials::Cap;
use axum::{
    Extension, Json,
    body::Body,
    extract::{Query, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StreamQuery {
    station: String,
    stream: String,
    listener: String,
    /// The playlist entry to serve, counting from 0 and wrapping; ignored for live streams.
    entry: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TitleQuery {
    listener: String,
}

#[derive(Serialize)]
pub(super) struct Metadata {
    title: Option<String>,
}

/// Resolves when the credential that opened a media response stops being valid: a new
/// root token, or a revoked browser session. Responses end with it.
fn revoked(
    app: &App,
    epoch: u64,
    cap: Cap,
) -> impl std::future::Future<Output = ()> + Send + 'static {
    let authority = app.config_authority.clone();
    let mut changes = authority.auth_changes();
    let root_revoked = async move {
        while authority.root_generation() == epoch {
            if let Err(tokio::sync::broadcast::error::RecvError::Closed) = changes.recv().await {
                break;
            }
        }
    };
    async move {
        if let Cap::Browser(lease) = cap {
            tokio::select! {
                () = root_revoked => {},
                () = lease.invalidated() => {},
            }
        } else {
            root_revoked.await;
        }
    }
}

pub(super) async fn radio(
    State(app): State<App>,
    Extension(super::RootGeneration(epoch)): Extension<super::RootGeneration>,
    Extension(cap): Extension<Cap>,
    Query(query): Query<StreamQuery>,
) -> Result<Response, StatusCode> {
    let listener =
        Uuid::parse_str(&query.listener).map_err(|_invalid_uuid| StatusCode::BAD_REQUEST)?;
    let url = crate::jukebox::resolve(&query.station, &query.stream)
        .map_err(|_missing_stream| StatusCode::NOT_FOUND)?;
    let revoked = revoked(&app, epoch, cap);
    let (content_type, chunks) = app
        .services
        .radio_listeners
        .open(listener, url, query.entry, revoked)
        .await
        .map_err(|error| match error {
            OpenError::Revoked => StatusCode::UNAUTHORIZED,
            OpenError::Duplicate => StatusCode::CONFLICT,
            OpenError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
            OpenError::Station(error) => {
                tracing::debug!("radio relay open failed: {error}");
                StatusCode::BAD_GATEWAY
            }
        })?;
    // Only serve inert media at this origin, including stations that use a generic binary type.
    let media = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if !(media.starts_with("audio/")
        || matches!(
            media.as_str(),
            "application/ogg" | "application/octet-stream" | "video/mp4" | "video/webm"
        ))
    {
        return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let mime =
        HeaderValue::from_str(&content_type).map_err(|_invalid_header| StatusCode::BAD_GATEWAY)?;
    Ok((
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            // A live relay always starts at the current station position. Encoded
            // bytes have no stable offsets after ICY metadata is removed.
            (header::ACCEPT_RANGES, HeaderValue::from_static("none")),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
        ],
        Body::from_stream(chunks),
    )
        .into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SpotifyQuery {
    listener: String,
    /// Stable across one browser's tracks: it gets the track after the last one served.
    follow: Option<String>,
}

/// How long a Spotify request waits for a track before answering 204 for a retry.
const SPOTIFY_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

/// One track of librespot's passthrough output, unchanged. 204 when nothing started
/// within `SPOTIFY_WAIT`, so the browser retries rather than hold an empty response.
pub(super) async fn spotify(
    State(app): State<App>,
    Extension(super::RootGeneration(epoch)): Extension<super::RootGeneration>,
    Extension(cap): Extension<Cap>,
    Query(query): Query<SpotifyQuery>,
) -> Result<Response, StatusCode> {
    let listener =
        Uuid::parse_str(&query.listener).map_err(|_invalid_uuid| StatusCode::BAD_REQUEST)?;
    let follow = query
        .follow
        .as_deref()
        .map(Uuid::parse_str)
        .transpose()
        .map_err(|_invalid_uuid| StatusCode::BAD_REQUEST)?;
    let feed = app.services.music.spotify_feed().clone();
    let Some(pages) = feed.wait_open(listener, follow, SPOTIFY_WAIT).await else {
        return Ok(StatusCode::NO_CONTENT.into_response());
    };
    let pages = futures::StreamExt::take_until(pages, Box::pin(revoked(&app, epoch, cap)));
    Ok((
        [
            (header::CONTENT_TYPE, HeaderValue::from_static("audio/ogg")),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (header::ACCEPT_RANGES, HeaderValue::from_static("none")),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
        ],
        Body::from_stream(pages),
    )
        .into_response())
}

pub(super) async fn spotify_title(
    State(app): State<App>,
    Query(query): Query<TitleQuery>,
) -> Result<impl IntoResponse, StatusCode> {
    let listener =
        Uuid::parse_str(&query.listener).map_err(|_invalid_uuid| StatusCode::BAD_REQUEST)?;
    let title = app
        .services
        .music
        .spotify_feed()
        .title(listener)
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(Metadata { title }),
    ))
}

pub(super) async fn radio_title(
    State(app): State<App>,
    Query(query): Query<TitleQuery>,
) -> Result<impl IntoResponse, StatusCode> {
    let listener =
        Uuid::parse_str(&query.listener).map_err(|_invalid_uuid| StatusCode::BAD_REQUEST)?;
    let title = app
        .services
        .radio_listeners
        .last_title(listener)
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(Metadata { title }),
    ))
}
