//! Playback selection, recovery, and transitions shared by every transport.
//! audio owns decoding/output, jukebox owns catalog storage, and ncspot owns IPC.
//! HostSessions is the sole session integration; no manager state is accessed here.
use anyhow::Result;
use std::future::Future;

mod librespot;
pub(crate) use librespot::Opened as LibrespotOpened;
mod navigation;
mod ncspot;
mod request;
pub(crate) use request::AudioReq;
use request::{Change, Reply, Source};

/// Session lifecycle operations needed by the managed Spotify player.
/// Implementations retain their normal lifecycle guards and rollback behavior,
/// using the same tmux server supplied when constructing Music.
pub(crate) trait HostSessions: Sync {
    fn host_sessions(&self) -> impl Future<Output = Vec<String>> + Send;
    fn launch(
        &self,
        name: &str,
        command: String,
        cols: Option<u16>,
        rows: Option<u16>,
    ) -> impl Future<Output = Result<String>> + Send;
    fn stop(&self, name: &str) -> impl Future<Output = Result<()>> + Send;
}

#[derive(Debug)]
struct Shared {
    selection: Option<Source>,
    volume: f32,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            selection: None,
            volume: 1.0,
        }
    }
}

pub(crate) struct Music {
    audio: crate::audio::Audio,
    tmux: crate::tmux::Tmux,
    // FIFO admission orders source changes, relative transport, and complete snapshots.
    transition: tokio::sync::Mutex<Shared>,
    ncspot: tokio::sync::Mutex<ncspot::Player>,
    /// The marked librespot terminal, while one runs.
    librespot: tokio::sync::Mutex<Option<String>>,
    spotify_feed: std::sync::Arc<crate::audio::spotify::SpotifyFeed>,
    /// Wakes the publication poll after a selection or player change, so a backed-off
    /// poll republishes (and applies a pending ncspot volume) promptly.
    changed: tokio::sync::Notify,
}

impl Music {
    pub(crate) fn new(tmux: crate::tmux::Tmux) -> Self {
        Self {
            audio: crate::audio::Audio::new(),
            tmux,
            transition: Default::default(),
            ncspot: Default::default(),
            librespot: Default::default(),
            spotify_feed: Default::default(),
            changed: tokio::sync::Notify::new(),
        }
    }

    /// librespot's relayed output, for "This device" listeners.
    pub(crate) fn spotify_feed(&self) -> &std::sync::Arc<crate::audio::spotify::SpotifyFeed> {
        &self.spotify_feed
    }

    /// Settings saves call this under the exclusive session boundary, while `select` holds
    /// `transition` and then takes the boundary to launch or stop the player. So this must
    /// not take `transition` (SW-256): the audio worker's FIFO queue already orders it.
    pub(crate) fn configure_output(&self, settings: crate::config::AudioOutputSettings) {
        self.audio.configure_output(settings);
    }

    pub(crate) fn output_device(&self) -> Option<String> {
        self.audio.state().output_device
    }

    pub(crate) async fn state(&self) -> crate::audio::AudioState {
        let shared = self.transition.lock().await;
        self.snapshot(&shared, false).await
    }

    async fn snapshot(&self, shared: &Shared, sync_volume: bool) -> crate::audio::AudioState {
        let mut state = self
            .ncspot
            .lock()
            .await
            .state(&self.tmux, sync_volume)
            .await
            .unwrap_or_else(|| self.audio.state());
        state.selection = shared.selection.as_ref().map(Into::into);
        state.volume = shared.volume;
        state
    }

    // The publication timer's read. Snapshot reads and client connections never issue
    // playback commands; playlists advance inside the audio feeder.
    pub(crate) async fn poll(&self) -> crate::audio::AudioState {
        let shared = self.transition.lock().await;
        self.snapshot(&shared, true).await
    }

    /// Whether the managed ncspot still has to take the chosen volume, which a poll applies
    /// once its IPC socket answers.
    pub(crate) async fn volume_pending(&self) -> bool {
        self.ncspot.lock().await.volume_pending()
    }

    /// Resolves after the next `select` or `open_spotify` (a stored permit if one already ran).
    pub(crate) async fn changed(&self) {
        self.changed.notified().await;
    }

    pub(crate) async fn recover(&self, sessions: &impl HostSessions) {
        if let Ok(root) = ncspot::runtime() {
            self.recover_ncspot(sessions, &root).await;
        }
        self.recover_librespot(sessions).await;
    }

    pub(crate) async fn open_spotify(
        &self,
        sessions: &impl HostSessions,
        cols: Option<u16>,
        rows: Option<u16>,
    ) -> Result<String> {
        let mut shared = self.transition.lock().await;
        let opened = self
            .open_ncspot(sessions, cols, rows, Some(shared.volume))
            .await;
        self.changed.notify_one();
        let session = opened?;
        shared.selection = Some(Source::Spotify);
        Ok(session)
    }

    pub(crate) async fn select(
        &self,
        sessions: &impl HostSessions,
        req: AudioReq,
    ) -> Option<crate::audio::AudioState> {
        let mut shared = self.transition.lock().await;
        let result = match req.change {
            Ok(change) => self.apply(sessions, &mut shared, change, req.volume).await,
            Err(error) => Err(error),
        };
        self.changed.notify_one();
        if let Err(error) = result {
            let mut reply = self.snapshot(&shared, false).await;
            reply.error = Some(format!("{error:#}"));
            if let Reply::Spotify(request_id) = req.reply {
                reply.request_id = request_id;
                reply.source = Some("ncspot".into());
                reply.session = None;
            }
            return Some(reply);
        }
        let (stop_ack, request_id) = match req.reply {
            Reply::None => return None,
            Reply::Stop(token) => (Some(token), None),
            Reply::Spotify(id) => (None, id),
        };
        let mut reply = self.snapshot(&shared, false).await;
        reply.stop_ack = stop_ack;
        reply.request_id = request_id;
        Some(reply)
    }

    async fn apply(
        &self,
        sessions: &impl HostSessions,
        shared: &mut Shared,
        change: Change,
        volume: Option<f32>,
    ) -> Result<()> {
        let gain = volume.unwrap_or(shared.volume);
        let selection = match change {
            Change::Volume => {
                if volume.is_some() && !self.ncspot.lock().await.set_volume(gain) {
                    self.audio.set_volume(gain);
                }
                shared.volume = gain;
                return Ok(());
            }
            Change::Stop => {
                self.stop_ncspot(sessions).await?;
                self.audio.stop_confirmed().await?;
                // Stop messages may carry the client's gain. Only explicit
                // volume/selection writes change gain; transport preserves it.
                return Ok(());
            }
            Change::Play => match &shared.selection {
                Some(current) => current.clone(),
                None => Source::ost(&crate::jukebox::catalog())?,
            },
            Change::Navigate(direction, hidden) => direction.navigate(
                shared.selection.as_ref(),
                &crate::jukebox::catalog(),
                &hidden,
            )?,
            Change::Select(source) => source,
        };
        let source = match &selection {
            Source::Spotify => {
                self.open_ncspot(sessions, None, None, Some(gain)).await?;
                None
            }
            Source::Station { station, stream } => Some(resolve_station(station, stream)?),
        };
        if let Some(source) = source.as_deref() {
            anyhow::ensure!(
                !crate::runtime::is_sidecar(),
                "Server audio output is unavailable in sidecar mode."
            );
            self.stop_ncspot(sessions).await?;
            self.audio.play(source, gain);
        }
        // Sending Play commits its generation. Retain the corresponding selection
        // even if the caller is cancelled or the worker misses the reply deadline.
        shared.selection = Some(selection);
        shared.volume = gain;
        if source.is_some() {
            self.audio.flush().await?;
        }
        Ok(())
    }
}

fn resolve_station(station: &str, stream: &str) -> Result<String> {
    crate::jukebox::catalog()
        .resolve(station, stream)
        .map_err(|e| anyhow::anyhow!("jukebox selection rejected: {e:#}"))
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::configure_test_output;
