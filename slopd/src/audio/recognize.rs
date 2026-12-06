//! Song recognition for a station: record a short clip from a fresh connection to its
//! stream, then ask songrec to identify it. Clients own eligibility and
//! discard results for a track that changed.
//!
//! A fresh connection starts where a listener would, so Ogg stations send their headers
//! and the clip decodes on its own. Dropping the future cancels the recording and kills
//! songrec.

use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::STREAM_IDLE;
use super::station_http::StationHttp;
use super::station_reach::Reach;

/// songrec fingerprints at most about twelve seconds; a little more covers a bad start.
const CLIP_SECONDS: usize = 14;
/// Recording runs in real time on a live stream; give a slow station some slack.
const RECORD_LIMIT: Duration = Duration::from_secs(25);
const SONGREC_LIMIT: Duration = Duration::from_secs(30);
/// Playlist files can arrive faster than real time; this many bytes are always enough.
const MAX_CLIP_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Recognized {
    pub artist: String,
    pub title: String,
}

#[derive(Debug)]
pub(crate) enum RecognizeError {
    /// songrec is not installed where the daemon can run it.
    Missing,
    /// The station or songrec failed; the message is for the user.
    Failed(String),
    NoMatch(String),
}

impl std::fmt::Display for RecognizeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => f.write_str("songrec is not installed on the daemon host"),
            Self::Failed(message) | Self::NoMatch(message) => f.write_str(message),
        }
    }
}

/// Sets the recording's cancel flag when the request goes away.
struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

pub(crate) async fn recognize(url: String, rate_kbps: u32) -> Result<Recognized, RecognizeError> {
    let Some(songrec) = crate::runtime::find_executable("songrec") else {
        return Err(RecognizeError::Missing);
    };
    let cancelled = Arc::new(AtomicBool::new(false));
    let guard = CancelOnDrop(cancelled.clone());
    let clip = tokio::task::spawn_blocking(move || record(&url, rate_kbps, &cancelled))
        .await
        .map_err(|error| RecognizeError::Failed(error.to_string()))??;
    drop(guard);

    let mut command = tokio::process::Command::new(songrec);
    command
        .arg("audio-file-to-recognized-song")
        .arg(clip.path())
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(SONGREC_LIMIT, command.output())
        .await
        .map_err(|_elapsed| RecognizeError::Failed("recognition timed out".into()))?
        .map_err(|error| RecognizeError::Failed(format!("could not start songrec: {error}")))?;
    drop(clip);
    match parse(&String::from_utf8_lossy(&output.stdout)) {
        Some(found) => Ok(found),
        None => Err(RecognizeError::NoMatch(short_error(
            &String::from_utf8_lossy(&output.stderr),
            "songrec found no matching track",
        ))),
    }
}

/// Write the clip to a private temporary file named for its container.
fn record(
    url: &str,
    rate_kbps: u32,
    cancelled: &Arc<AtomicBool>,
) -> Result<tempfile::NamedTempFile, RecognizeError> {
    // Playlist entries come from the upstream: they keep the catalog URL's reach.
    let reach = Reach::of_station(url);
    let resolved = if super::m3u::is_playlist_url(url) {
        let entries = super::m3u::fetch(url, cancelled.clone())
            .map_err(|error| RecognizeError::Failed(format!("{error:#}")))?;
        entries
            .first()
            .map(|entry| entry.url.clone())
            .ok_or_else(|| RecognizeError::Failed("empty playlist".into()))?
    } else {
        url.to_owned()
    };
    let http = StationHttp::new(reach, cancelled.clone(), STREAM_IDLE);
    let (mime, mut body) = http
        .open(&resolved, |_title| {})
        .map_err(|error| RecognizeError::Failed(format!("could not open the station: {error}")))?;
    let mut clip = tempfile::Builder::new()
        .prefix("slopworld-recognize-")
        .suffix(extension(&mime))
        .tempfile()
        .map_err(|error| RecognizeError::Failed(format!("could not create a clip: {error}")))?;
    // Bitrate tells how many bytes make the clip; unknown rates assume 320 kbps.
    let rate = if rate_kbps == 0 { 320 } else { rate_kbps } as usize;
    let wanted = (rate * 1000 / 8 * CLIP_SECONDS).min(MAX_CLIP_BYTES);
    let started = Instant::now();
    let mut written = 0;
    let mut buffer = vec![0; 16 * 1024];
    while written < wanted {
        if cancelled.load(Ordering::Acquire) {
            return Err(RecognizeError::Failed("recognition was cancelled".into()));
        }
        if started.elapsed() > RECORD_LIMIT {
            break;
        }
        let count = body
            .read(&mut buffer)
            .map_err(|error| RecognizeError::Failed(format!("the station stopped: {error}")))?;
        if count == 0 {
            break;
        }
        clip.write_all(buffer.get(..count).unwrap_or_default())
            .map_err(|error| {
                RecognizeError::Failed(format!("could not write the clip: {error}"))
            })?;
        written += count;
    }
    if written == 0 {
        return Err(RecognizeError::Failed("the station sent no audio".into()));
    }
    clip.flush()
        .map_err(|error| RecognizeError::Failed(format!("could not write the clip: {error}")))?;
    Ok(clip)
}

fn extension(mime: &str) -> &'static str {
    let media = mime
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match media.as_str() {
        "audio/ogg" | "application/ogg" | "audio/vorbis" | "audio/opus" => ".ogg",
        "audio/aac" | "audio/aacp" | "audio/x-aac" => ".aac",
        "audio/flac" | "audio/x-flac" => ".flac",
        "audio/wav" | "audio/x-wav" | "audio/wave" => ".wav",
        _ => ".mp3",
    }
}

/// songrec prints Shazam's JSON, possibly after progress lines; artist is `track.subtitle`.
pub(crate) fn parse(output: &str) -> Option<Recognized> {
    let first = output.find('{')?;
    let last = output.rfind('}')?;
    let value: serde_json::Value = serde_json::from_str(output.get(first..=last)?).ok()?;
    let track = value.get("track")?;
    let artist = track.get("subtitle")?.as_str()?.trim();
    let title = track.get("title")?.as_str()?.trim();
    (!artist.is_empty() && !title.is_empty()).then(|| Recognized {
        artist: artist.to_owned(),
        title: title.to_owned(),
    })
}

/// The first nonempty stderr line, at most 240 characters (`SongRecognizer.ShortError`).
pub(crate) fn short_error(stderr: &str, fallback: &str) -> String {
    let line = stderr.trim().lines().next().unwrap_or_default().trim();
    if line.is_empty() {
        return fallback.to_owned();
    }
    line.chars().take(240).collect()
}

#[cfg(test)]
#[path = "recognize_tests.rs"]
mod tests;
