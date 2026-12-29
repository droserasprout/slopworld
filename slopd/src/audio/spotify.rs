//! Spotify for "This device": librespot's passthrough output, relayed to browsers
//! without decoding. librespot writes Spotify's own Ogg Vorbis pages to a FIFO, a new
//! logical stream per track (and per seek), as fast as the FIFO drains; this feed reads
//! them at playback speed, keeps the current and previous track, and serves each
//! listener one track per response, as the radio relay serves playlist entries.
//! `music::librespot` owns the player process; this module owns only its output.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use axum::body::Bytes;
use futures::{Stream, stream};
use tokio::sync::watch;
use uuid::Uuid;

use super::ogg::{self, Page};

/// How far reading runs ahead of playback, and how much a new listener starts with.
/// librespot reports positions as if it played what it wrote, so this is also how far
/// the browser may lag the Spotify app.
const LEAD: Duration = Duration::from_secs(4);
/// A track larger than this is not buffered further; its listeners stop at the cap.
const MAX_TRACK_BYTES: usize = 32 * 1024 * 1024;
/// Follow identities remembered for the next-track handoff.
const MAX_FOLLOWERS: usize = 64;
const DEFAULT_RATE: u32 = 44_100;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TrackInfo {
    pub title: String,
    pub artists: String,
}

impl TrackInfo {
    pub(crate) fn line(&self) -> String {
        if self.artists.is_empty() {
            self.title.clone()
        } else {
            format!("{} - {}", self.artists, self.title)
        }
    }
}

struct Track {
    /// Counts logical streams since the feed started; listeners follow by number.
    number: u64,
    serial: u32,
    pages: Vec<Bytes>,
    granules: Vec<Option<u64>>,
    /// Pages before the first one with audio: the three Vorbis header packets.
    headers: usize,
    rate: u32,
    bytes: usize,
    ended: bool,
    info: TrackInfo,
}

#[derive(Default)]
struct State {
    previous: Option<Track>,
    current: Option<Track>,
    next_number: u64,
    /// The last track number each follow identity was served.
    served: HashMap<Uuid, u64>,
    /// Track titles by listener, for the title poll.
    listening: HashMap<Uuid, u64>,
    info: TrackInfo,
}

impl State {
    fn track(&self, number: u64) -> Option<&Track> {
        [self.previous.as_ref(), self.current.as_ref()]
            .into_iter()
            .flatten()
            .find(|track| track.number == number)
    }

    fn accept(&mut self, page: Page) {
        let starts = page.bos
            || self
                .current
                .as_ref()
                .is_none_or(|track| track.serial != page.serial);
        if starts {
            if let Some(track) = self.current.as_mut() {
                track.ended = true;
            }
            let number = self.next_number;
            self.next_number += 1;
            self.previous = self.current.take();
            self.current = Some(Track {
                number,
                serial: page.serial,
                pages: Vec::new(),
                granules: Vec::new(),
                headers: 0,
                rate: DEFAULT_RATE,
                bytes: 0,
                ended: false,
                info: self.info.clone(),
            });
        }
        let Some(track) = self.current.as_mut() else {
            return;
        };
        if let Some(rate) = ogg::vorbis_rate(page.body()) {
            track.rate = rate;
        }
        // Header pages carry granule 0; audio starts with the first positive granule.
        if track.headers == track.pages.len() && page.granule.is_none_or(|granule| granule == 0) {
            track.headers += 1;
        }
        if track.bytes + page.bytes.len() <= MAX_TRACK_BYTES {
            track.bytes += page.bytes.len();
            track.granules.push(page.granule);
            track.pages.push(Bytes::from(page.bytes));
        }
        if page.eos {
            track.ended = true;
        }
    }

    /// Where a listener starts: the next track after the one it was served, from its
    /// first page; else the current track joined `LEAD` behind its newest page.
    fn start(&mut self, follow: Option<Uuid>) -> Option<(u64, usize)> {
        let last = follow.and_then(|id| self.served.get(&id).copied());
        let (number, index) = match last {
            Some(last) => {
                let next = [self.previous.as_ref(), self.current.as_ref()]
                    .into_iter()
                    .flatten()
                    .find(|track| track.number > last)?;
                (next.number, 0)
            }
            None => {
                let track = self.current.as_ref().filter(|track| !track.ended)?;
                (track.number, join_index(track))
            }
        };
        if let Some(id) = follow {
            if self.served.len() >= MAX_FOLLOWERS && !self.served.contains_key(&id) {
                self.served.clear();
            }
            self.served.insert(id, number);
        }
        Some((number, index))
    }
}

/// The page a joining listener starts from: about `LEAD` before the newest page, so it
/// has the same buffer as a listener that followed from the track's start.
fn join_index(track: &Track) -> usize {
    let newest = track.granules.iter().rev().find_map(|granule| *granule);
    let Some(newest) = newest else {
        return track.headers;
    };
    let back = u64::from(track.rate) * LEAD.as_secs();
    let floor = newest.saturating_sub(back);
    (track.headers..track.pages.len())
        .find(|&index| {
            track
                .granules
                .get(index)
                .copied()
                .flatten()
                .is_some_and(|granule| granule >= floor)
        })
        .unwrap_or(track.headers)
}

/// Held by the reader thread; releases its FIFO when the thread ends, by unwinding too.
struct ReadingClaim {
    feed: Arc<SpotifyFeed>,
    fifo: PathBuf,
}

impl Drop for ReadingClaim {
    fn drop(&mut self) {
        self.feed.release(&self.fifo);
    }
}

#[derive(Default)]
pub(crate) struct SpotifyFeed {
    state: Mutex<State>,
    revision: watch::Sender<u64>,
    reading: Mutex<Option<PathBuf>>,
}

impl SpotifyFeed {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn bump(&self) {
        self.revision.send_modify(|revision| *revision += 1);
    }

    /// Read `fifo` for the rest of the daemon's life; repeated calls for one path are
    /// no-ops. `events` is the directory the onevent script writes track details to.
    pub(crate) fn start(self: &Arc<Self>, fifo: PathBuf, events: PathBuf) {
        {
            let mut reading = self.reading.lock().unwrap_or_else(|p| p.into_inner());
            if reading.as_deref() == Some(fifo.as_path()) {
                return;
            }
            *reading = Some(fifo.clone());
        }
        // The thread owns the claim. A relay panic, or a spawn failure that drops the
        // closure unrun, releases the path; otherwise `start` would refuse it for good.
        let claim = ReadingClaim {
            feed: self.clone(),
            fifo,
        };
        let spawned = std::thread::Builder::new()
            .name("spotify-feed".into())
            .spawn(move || claim.feed.read_loop(&claim.fifo, &events));
        if let Err(error) = spawned {
            tracing::warn!("spotify: could not start the passthrough reader: {error}");
        }
    }

    /// Withdraw `fifo`'s claim unless a later `start` already replaced it.
    fn release(&self, fifo: &Path) {
        let mut reading = self.reading.lock().unwrap_or_else(|p| p.into_inner());
        if reading.as_deref() == Some(fifo) {
            *reading = None;
        }
    }

    fn read_loop(&self, fifo: &Path, events: &Path) {
        loop {
            if self
                .reading
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .as_deref()
                != Some(fifo)
            {
                return;
            }
            // Opening for writing too keeps the FIFO from reporting end of file
            // whenever librespot closes its sink between tracks or on pause.
            match std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(fifo)
            {
                Ok(mut input) => self.relay(&mut input, events),
                Err(error) => tracing::debug!("spotify: cannot open {}: {error}", fifo.display()),
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }

    /// Accept pages at playback speed until the input fails.
    fn relay(&self, input: &mut impl io::Read, events: &Path) {
        let mut pacer = Pacer::default();
        let mut stamp = None;
        loop {
            let page = match ogg::read_page(input) {
                Ok(Some(page)) => page,
                Ok(None) => return,
                Err(error) => {
                    tracing::debug!("spotify: passthrough read failed: {error}");
                    return;
                }
            };
            self.refresh_info(events, &mut stamp);
            let wait = pacer.advance(&page, Instant::now());
            self.lock().accept(page);
            self.bump();
            if !wait.is_zero() {
                std::thread::sleep(wait);
            }
        }
    }

    /// Apply the latest `track_changed` details once they change on disk.
    fn refresh_info(&self, events: &Path, stamp: &mut Option<SystemTime>) {
        let path = events.join("track");
        let modified = std::fs::metadata(&path)
            .and_then(|meta| meta.modified())
            .ok();
        if modified.is_none() || modified == *stamp {
            return;
        }
        *stamp = modified;
        let Ok(text) = std::fs::read(&path) else {
            return;
        };
        let info = parse_info(&text);
        let mut state = self.lock();
        state.info = info.clone();
        if let Some(track) = state.current.as_mut() {
            track.info = info;
        }
    }

    pub(crate) fn title(&self, listener: Uuid) -> Option<Option<String>> {
        let state = self.lock();
        let number = *state.listening.get(&listener)?;
        Some(
            state
                .track(number)
                .map(|track| track.info.line())
                .filter(|line| !line.is_empty()),
        )
    }

    /// `open`, waiting up to `limit` for a track to start: between tracks, or until
    /// someone picks this device in a Spotify app.
    pub(crate) async fn wait_open(
        self: &Arc<Self>,
        listener: Uuid,
        follow: Option<Uuid>,
        limit: Duration,
    ) -> Option<impl Stream<Item = io::Result<Bytes>> + Send + 'static> {
        let deadline = tokio::time::Instant::now() + limit;
        let mut changes = self.revision.subscribe();
        loop {
            changes.mark_unchanged();
            if let Some(pages) = self.open(listener, follow) {
                return Some(pages);
            }
            tokio::time::timeout_at(deadline, changes.changed())
                .await
                .ok()?
                .ok()?;
        }
    }

    /// One track for `listener`: the next one for `follow`, else the current one live.
    /// `None` while nothing plays.
    pub(crate) fn open(
        self: &Arc<Self>,
        listener: Uuid,
        follow: Option<Uuid>,
    ) -> Option<impl Stream<Item = io::Result<Bytes>> + Send + 'static> {
        let (number, start) = {
            let mut state = self.lock();
            let (number, start) = state.start(follow)?;
            if state.listening.len() >= MAX_FOLLOWERS {
                state.listening.clear();
            }
            state.listening.insert(listener, number);
            (number, start)
        };
        let feed = self.clone();
        let changes = self.revision.subscribe();
        // A listener joining mid-track gets the header pages before its first page. One that
        // starts within or right after them reads the track from its first page instead:
        // more headers may still arrive.
        let headers = self.lock().track(number).map_or(0, |track| track.headers);
        let (headers, index) = if start > headers {
            (headers, start)
        } else {
            (0, 0)
        };
        let cursor = Cursor {
            header: 0,
            headers,
            index,
        };
        Some(stream::unfold(
            (feed, changes, cursor),
            move |(feed, mut changes, mut cursor)| async move {
                loop {
                    let next = {
                        let state = feed.lock();
                        let track = state.track(number)?;
                        if cursor.header < cursor.headers {
                            cursor.header += 1;
                            track.pages.get(cursor.header - 1).cloned()
                        } else if let Some(page) = track.pages.get(cursor.index).cloned() {
                            cursor.index += 1;
                            Some(page)
                        } else if track.ended {
                            return None;
                        } else {
                            None
                        }
                    };
                    if let Some(page) = next {
                        return Some((Ok(page), (feed, changes, cursor)));
                    }
                    changes.changed().await.ok()?;
                }
            },
        ))
    }
}

struct Cursor {
    /// Header pages sent so far, of `headers` to send before `index`.
    header: usize,
    headers: usize,
    index: usize,
}

/// Holds reading to playback speed: audio may run at most `LEAD` ahead of the wall
/// clock, and a stall (pause, buffering) lets the clock catch up instead of bursting.
#[derive(Default)]
struct Pacer {
    serial: Option<u32>,
    granule: Option<u64>,
    rate: Option<u32>,
    /// Audio read so far, and audio the clock says has played.
    read: Duration,
    played: Duration,
    last: Option<Instant>,
}

impl Pacer {
    fn advance(&mut self, page: &Page, now: Instant) -> Duration {
        if let Some(rate) = ogg::vorbis_rate(page.body()) {
            self.rate = Some(rate);
        }
        if let Some(last) = self.last {
            self.played = (self.played + now.duration_since(last)).min(self.read);
        }
        self.last = Some(now);
        if self.serial != Some(page.serial) {
            self.serial = Some(page.serial);
            self.granule = None;
        }
        let Some(granule) = page.granule.filter(|granule| *granule > 0) else {
            return Duration::ZERO;
        };
        // A stream's first audio page counts from zero after a seek as well.
        let start = self.granule.unwrap_or(granule);
        self.granule = Some(granule);
        let rate = u64::from(self.rate.unwrap_or(DEFAULT_RATE));
        self.read += Duration::from_micros(granule.saturating_sub(start) * 1_000_000 / rate);
        self.read.saturating_sub(self.played).saturating_sub(LEAD)
    }
}

/// The onevent script writes `TRACK_ID`, `NAME` and `ARTISTS` NUL-separated; librespot
/// joins several artists with newlines.
fn parse_info(text: &[u8]) -> TrackInfo {
    let text = String::from_utf8_lossy(text);
    let mut fields = text.split('\0');
    let _id = fields.next();
    let title = fields.next().unwrap_or_default().trim().to_owned();
    let artists = fields
        .next()
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|artist| !artist.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    TrackInfo { title, artists }
}

#[cfg(test)]
#[path = "spotify_tests.rs"]
mod tests;
