//! Root-only CRUD for user jukebox station definitions.

use crate::api::protobuf::Proto;
use crate::shared::wire;

use axum::extract::{Path, State};
use axum::http::StatusCode;

use super::super::{ApiResult, App, err};
use crate::jukebox::SaveMode;

pub(crate) async fn jukebox_presets() -> ApiResult<wire::JukeboxCatalog> {
    // The regular catalog omits URLs before sending data to clients.
    // This editor endpoint requires root and returns the complete user definition for the form.
    let stations = crate::jukebox::Catalog::user_presets()
        .into_iter()
        .map(|station| wire::Station {
            id: station.id,
            default_rate: station.default_rate,
            metadata: Some(wire::StationMetadata {
                name: station.metadata.name,
                donate: station.metadata.donate,
                title_regex: station.metadata.title_regex,
            }),
            streams: station
                .streams
                .into_iter()
                .map(|stream| wire::StationStream {
                    playlist: stream.is_playlist(),
                    rate: stream.rate,
                    key: stream.key,
                    url: stream.url,
                })
                .collect(),
        })
        .collect::<Vec<_>>();
    Ok(Proto(wire::JukeboxCatalog { stations }))
}

pub(crate) async fn create_jukebox_preset(
    State(m): State<App>,
    Proto(body): Proto<wire::Station>,
) -> ApiResult<wire::Ack> {
    save(m, body, None).await
}

pub(crate) async fn update_jukebox_preset(
    State(m): State<App>,
    Path(id): Path<String>,
    Proto(body): Proto<wire::Station>,
) -> ApiResult<wire::Ack> {
    save(m, body, Some(id)).await
}

pub(crate) async fn delete_jukebox_preset(
    State(m): State<App>,
    Path(id): Path<String>,
) -> ApiResult<wire::Ack> {
    let deleted = tokio::task::spawn_blocking(move || crate::jukebox::delete_user(&id))
        .await
        .map_err(|error| err(StatusCode::INTERNAL_SERVER_ERROR, error))?;
    deleted.map_err(jukebox_error)?;
    reload_after_mutation(&m).await?;
    Ok(Proto(wire::Ack { ok: true }))
}

async fn save(m: App, body: wire::Station, original_id: Option<String>) -> ApiResult<wire::Ack> {
    let station = station_from_wire(body);
    if let Some(original_id) = &original_id
        && station.id != *original_id
    {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "Keep the station ID unchanged when you edit it.",
        ));
    }
    let mode = if original_id.is_some() {
        SaveMode::Update
    } else {
        SaveMode::Create
    };
    tokio::task::spawn_blocking(move || crate::jukebox::save_user(station, mode))
        .await
        .map_err(|error| err(StatusCode::INTERNAL_SERVER_ERROR, error))?
        .map_err(jukebox_error)?;
    reload_after_mutation(&m).await?;
    Ok(Proto(wire::Ack { ok: true }))
}

async fn reload_after_mutation(m: &App) -> Result<(), super::super::ApiError> {
    m.services.reload_jukebox_if_changed(&m.sessions, true).await.map_err(|error| {
        err(StatusCode::INTERNAL_SERVER_ERROR, format!(
            "The change was saved to disk, but the live jukebox catalog could not reload. Fix the station definitions to apply it: {error:#}"
        ))
    })?;
    Ok(())
}

fn station_from_wire(body: wire::Station) -> crate::jukebox::Station {
    let metadata = body.metadata.unwrap_or_default();
    crate::jukebox::Station {
        id: body.id,
        default_rate: body.default_rate,
        metadata: crate::jukebox::Metadata {
            name: metadata.name,
            donate: metadata.donate,
            title_regex: metadata.title_regex,
        },
        streams: body
            .streams
            .into_iter()
            .map(|stream| crate::jukebox::Stream {
                rate: stream.rate,
                key: stream.key,
                url: stream.url,
            })
            .collect(),
    }
}

fn jukebox_error(error: crate::jukebox::JukeboxError) -> super::super::protobuf::ApiError {
    let status = match &error {
        crate::jukebox::JukeboxError::Missing(_) => StatusCode::NOT_FOUND,
        crate::jukebox::JukeboxError::Invalid(_) => StatusCode::BAD_REQUEST,
        crate::jukebox::JukeboxError::Conflict(_) => StatusCode::CONFLICT,
        crate::jukebox::JukeboxError::Storage(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    err(status, error)
}

pub(crate) async fn jukebox_likes() -> ApiResult<wire::JukeboxLikes> {
    let text = tokio::task::spawn_blocking(crate::jukebox_likes::read)
        .await
        .map_err(|error| err(StatusCode::INTERNAL_SERVER_ERROR, error))?
        .map_err(|error| err(StatusCode::INTERNAL_SERVER_ERROR, format!("{error:#}")))?;
    let likes = crate::jukebox_likes::parse(&text)
        .into_iter()
        .map(|like| wire::JukeboxLike {
            at: like.at,
            source: like.source,
            artist: like.artist,
            title: like.title,
            original_artist: like.original_artist,
            original_title: like.original_title,
        })
        .collect();
    Ok(Proto(wire::JukeboxLikes {
        likes,
        text,
        path: crate::jukebox_likes::path().display().to_string(),
    }))
}

pub(crate) async fn add_jukebox_like(
    Proto(body): Proto<wire::JukeboxLike>,
) -> ApiResult<wire::Ack> {
    if body.title.trim().is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "nothing is playing"));
    }
    let like = crate::jukebox_likes::Like {
        at: body.at,
        source: body.source,
        artist: body.artist,
        title: body.title,
        original_artist: body.original_artist,
        original_title: body.original_title,
    };
    tokio::task::spawn_blocking(move || crate::jukebox_likes::append(&like))
        .await
        .map_err(|error| err(StatusCode::INTERNAL_SERVER_ERROR, error))?
        .map_err(|error| err(StatusCode::INTERNAL_SERVER_ERROR, format!("{error:#}")))?;
    Ok(Proto(wire::Ack { ok: true }))
}

pub(crate) async fn edit_jukebox_likes(
    Proto(body): Proto<wire::JukeboxLikesEdit>,
) -> ApiResult<wire::Ack> {
    tokio::task::spawn_blocking(move || crate::jukebox_likes::replace(&body.text, &body.original))
        .await
        .map_err(|error| err(StatusCode::INTERNAL_SERVER_ERROR, error))?
        .map_err(|error| match error {
            crate::jukebox_likes::LikesError::Conflict => err(StatusCode::CONFLICT, error),
            crate::jukebox_likes::LikesError::Storage(_) => {
                err(StatusCode::INTERNAL_SERVER_ERROR, error)
            }
        })?;
    Ok(Proto(wire::Ack { ok: true }))
}

/// Recognition holds the request open while it records; a client that cancels closes it,
/// which drops this future and stops the recording and songrec.
pub(crate) async fn recognize_song(
    Proto(body): Proto<wire::RecognizeReq>,
) -> ApiResult<wire::RecognizeResult> {
    use crate::audio::recognize::{RecognizeError, recognize};
    let catalog = crate::jukebox::catalog();
    let stream = catalog
        .stations
        .iter()
        .find(|station| station.id == body.station)
        .and_then(|station| {
            station
                .streams
                .iter()
                .find(|stream| stream.key == body.stream)
        })
        .ok_or_else(|| {
            err(
                StatusCode::NOT_FOUND,
                "This station or stream is no longer available.",
            )
        })?;
    let url = crate::jukebox::resolve(&body.station, &body.stream).map_err(|_missing| {
        err(
            StatusCode::NOT_FOUND,
            "This station or stream is no longer available.",
        )
    })?;
    let found = recognize(url, stream.rate)
        .await
        .map_err(|error| match error {
            RecognizeError::Missing => err(StatusCode::NOT_IMPLEMENTED, error),
            RecognizeError::NoMatch(_) => err(StatusCode::NOT_FOUND, error),
            RecognizeError::Failed(_) => err(StatusCode::BAD_GATEWAY, error),
        })?;
    Ok(Proto(wire::RecognizeResult {
        artist: found.artist,
        title: found.title,
    }))
}

#[cfg(test)]
#[path = "jukebox_tests.rs"]
mod tests;

/// Device discovery is blocking ALSA work; it never runs on a Tokio executor thread.
pub(crate) async fn audio_outputs(State(m): State<App>) -> ApiResult<wire::AudioOutputs> {
    let devices = tokio::task::spawn_blocking(crate::audio::output_devices)
        .await
        .map_err(|error| err(StatusCode::INTERNAL_SERVER_ERROR, error))?
        .map_err(|error| err(StatusCode::INTERNAL_SERVER_ERROR, error))?;
    use crate::config::{AudioBackend, AudioOutputSettings};
    // Discovery previews the same preference policy as playback without opening streams.
    let auto_devices = [
        ("auto", AudioBackend::Auto),
        ("pulse", AudioBackend::Pulse),
        ("default", AudioBackend::Default),
    ]
    .into_iter()
    .map(|(key, backend)| {
        let settings = AudioOutputSettings {
            backend,
            device: String::new(),
        };
        let id = crate::audio::preferred_ids(&settings)
            .into_iter()
            .find(|id| devices.iter().any(|(candidate, _)| candidate == id))
            .unwrap_or_default();
        (key.to_owned(), id)
    })
    .collect();
    Ok(Proto(wire::AudioOutputs {
        auto_devices,
        devices: devices
            .into_iter()
            .map(|(id, name)| wire::AudioOutputDevice { id, name })
            .collect(),
        active_device: m.services.music.output_device(),
    }))
}
