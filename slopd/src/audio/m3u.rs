//! Remote m3u playlists used as station streams (the OST is one). The daemon fetches the
//! playlist itself; the shared player walks its entries and relay listeners open one
//! entry per request. Entries resolve against the playlist URL and must be HTTP(S): a
//! remote playlist never names a file on this host. Entries keep the playlist's reach.

use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use anyhow::{Context, Result, bail, ensure};

use super::STREAM_IDLE;
use super::station_http::StationHttp;
use super::station_reach::Reach;

/// Larger playlists are refused rather than truncated.
const MAX_BYTES: u64 = 256 * 1024;
const MAX_ENTRIES: usize = 1000;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct RemoteEntry {
    pub(crate) url: String,
    /// The `#EXTINF` title, else the file name without its extension.
    pub(crate) title: String,
}

/// Whether a stream URL names a playlist rather than an audio stream.
pub(crate) fn is_playlist_url(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|url| {
        let path = url.path().to_ascii_lowercase();
        path.ends_with(".m3u") || path.ends_with(".m3u8")
    })
}

/// Fetch and parse a playlist; `cancelled` aborts the request like any station read.
pub(crate) fn fetch(url: &str, cancelled: Arc<AtomicBool>) -> Result<Vec<RemoteEntry>> {
    let http = StationHttp::new(Reach::of_station(url), cancelled, STREAM_IDLE);
    let (_, body) = http
        .open(url, |_| {})
        .with_context(|| format!("fetching playlist {url}"))?;
    let mut text = String::new();
    body.take(MAX_BYTES + 1)
        .read_to_string(&mut text)
        .with_context(|| format!("reading playlist {url}"))?;
    ensure!(
        text.len() as u64 <= MAX_BYTES,
        "playlist {url} is larger than {MAX_BYTES} bytes"
    );
    parse(url, &text)
}

pub(crate) fn parse(base: &str, text: &str) -> Result<Vec<RemoteEntry>> {
    let base = url::Url::parse(base).with_context(|| format!("invalid playlist URL {base}"))?;
    let mut entries = Vec::new();
    let mut title = None;
    // `.m3u8` files often start with a byte order mark, which would make the header an entry.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    for line in text.lines().map(str::trim) {
        // Only HLS uses these tags. Its entries are stream variants or short segments of a
        // moving window, which would fail to decode or play once and go stale.
        ensure!(
            !line.starts_with("#EXT-X-"),
            "HLS streams are not supported; use the station's MP3, AAC or Ogg address"
        );
        if let Some(info) = line.strip_prefix("#EXTINF:") {
            // `#EXTINF:<seconds>,<title>`: the title is everything after the first comma.
            title = info
                .split_once(',')
                .map(|(_, name)| name.trim().to_owned())
                .filter(|name| !name.is_empty());
            continue;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let url = base
            .join(line)
            .with_context(|| format!("invalid playlist entry {line:?}"))?;
        if !matches!(url.scheme(), "http" | "https") {
            bail!("playlist entry {line:?} is not HTTP(S)");
        }
        ensure!(
            entries.len() < MAX_ENTRIES,
            "playlist has more than {MAX_ENTRIES} entries"
        );
        let title = title.take().unwrap_or_else(|| file_title(&url));
        entries.push(RemoteEntry {
            url: url.into(),
            title,
        });
    }
    ensure!(!entries.is_empty(), "playlist {base} has no entries");
    Ok(entries)
}

fn file_title(url: &url::Url) -> String {
    let name = url
        .path_segments()
        .and_then(|mut segments| segments.next_back())
        .unwrap_or_default();
    let name = percent_encoding::percent_decode_str(name).decode_utf8_lossy();
    name.rsplit_once('.')
        .map_or(name.as_ref(), |(stem, _)| stem)
        .to_owned()
}

#[cfg(test)]
#[path = "m3u_tests.rs"]
mod tests;
