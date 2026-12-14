//! Play station and file audio on the host for daemon radio output.
//! A feeder decodes URLs and files into a ring buffer suitable for audio callbacks.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;

mod control;
mod health;
pub(crate) mod m3u;
pub(crate) mod ogg;
mod output_source;
mod playback;
pub(crate) use playback::{
    host_output_available, host_output_available_cached, output_devices, preferred_ids,
};
mod queue;
pub(crate) mod recognize;
pub(crate) mod relay;
mod ring;
pub(crate) mod spotify;
mod station;
mod station_http;
mod station_reach;
#[cfg(test)]
mod test_support;
mod title;
mod worker;

use control::Control;
use playback::{OutputFactory, RodioOutputFactory};
use worker::{Cmd, WorkerMsg, run};

pub(crate) const CONNECT: Duration = Duration::from_secs(15);
/// Limit the time to open headers and the decoder. Clear this deadline after each successful response.
/// STREAM_IDLE controls the live response body separately.
pub(crate) const OPEN: Duration = Duration::from_secs(10);
// A live station should deliver encoded audio within this interval.
// After a network change, the old TCP connection can remain open without delivering data or reporting an error.
// The body timeout triggers reconnection without limiting the total stream duration.
pub(crate) const STREAM_IDLE: Duration = Duration::from_secs(30);
pub(crate) const REOPEN_PAUSE: Duration = Duration::from_secs(2);
/// A full ring frees one slot per chunk (4096 samples, ~46 ms at 44.1 kHz stereo) and holds
/// seconds of audio, so the feeder retries about every half chunk; the cap keeps its
/// cancel/generation check responsive.
pub(crate) const RING_FULL_POLL: Duration = Duration::from_millis(20);
/// Slice for the reconnect pause, so a new selection or cancel ends it promptly.
const RETRY_POLL: Duration = Duration::from_millis(50);

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct AudioState {
    pub selection: Option<crate::shared::wire::AudioSelection>,
    pub stop_ack: Option<String>,
    pub request_id: Option<String>,
    #[serde(skip)]
    pub output_device: Option<String>,
    pub active: bool,
    pub playing: bool,
    pub source: Option<String>,
    pub volume: f32,
    pub error: Option<String>,
    pub title: Option<String>,
    pub session: Option<String>,
}

/// A shared player handle. Cloning has little cost, and callers can use it from any thread.
/// Each method sends a message.
pub struct Audio {
    inner: Arc<AudioInner>,
}

struct AudioInner {
    tx: Sender<WorkerMsg>,
    state: Arc<Mutex<AudioState>>,
    control: Arc<Control>,
}

impl Clone for Audio {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl Drop for AudioInner {
    fn drop(&mut self) {
        // Arc drops the inner value exactly once, including simultaneous final clone drops.
        // Completion senders outlive callers, so channel closure cannot signal shutdown.
        drop(self.tx.send(WorkerMsg::Shutdown));
    }
}

impl Audio {
    pub fn new() -> Audio {
        Self::with_factory(Arc::new(RodioOutputFactory))
    }

    #[cfg(test)]
    pub(crate) fn simulated() -> Self {
        Self::with_factory(Arc::new(
            test_support::FakeOutputFactory(Default::default()),
        ))
    }

    fn with_factory(factory: Arc<dyn OutputFactory>) -> Audio {
        let (tx, rx) = std::sync::mpsc::channel();
        let state = Arc::new(Mutex::new(AudioState {
            volume: 1.0,
            ..Default::default()
        }));
        let control = Arc::new(Control::new());

        let worker_state = state.clone();
        let failure_state = state.clone();
        let worker_control = control.clone();
        let failure_control = control.clone();
        let worker_tx = tx.clone();
        // The final public handle sends Shutdown; opener completions may keep the channel alive.
        let spawned = std::thread::Builder::new()
            .name("slopd audio".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run(rx, worker_state, worker_control, worker_tx, factory)
                }));
                if result.is_err() {
                    let (source, generation) = failure_control.snapshot();
                    failure_control.fail_request(
                        &failure_state,
                        source.as_deref(),
                        generation,
                        "audio worker terminated unexpectedly".to_string(),
                    );
                }
            });
        if let Err(e) = spawned {
            fail(&state, format!("audio worker failed to start: {e}"));
        }

        Audio {
            inner: Arc::new(AudioInner { tx, state, control }),
        }
    }

    /// `source` is a URL, file path, or directory. `volume` ranges from 0 to 1.
    pub fn play(&self, source: &str, volume: f32) {
        if crate::runtime::is_sidecar() {
            self.reject(
                "Audio playback is unavailable in sidecar mode. Play on This device in the client.",
            );
            return;
        }
        let volume = volume.clamp(0.0, 1.0);
        self.inner
            .control
            .volume
            .store(volume.to_bits(), Ordering::Release);
        let generation = self.inner.control.play(source);
        self.send(
            WorkerMsg::Command(Cmd::Play {
                source: source.to_string(),
                generation,
            }),
            "play",
        );
    }

    pub(crate) fn configure_output(&self, settings: crate::config::AudioOutputSettings) {
        self.send(
            WorkerMsg::Command(Cmd::Configure(settings)),
            "configure output",
        );
    }

    pub fn set_volume(&self, volume: f32) {
        let volume = volume.clamp(0.0, 1.0);
        self.inner
            .control
            .volume
            .store(volume.to_bits(), Ordering::Release);
        self.send(WorkerMsg::Command(Cmd::Volume(volume)), "set volume");
    }

    pub fn stop(&self) {
        let generation = self.inner.control.stop();
        self.send(WorkerMsg::Command(Cmd::Stop { generation }), "stop");
    }

    pub(crate) async fn flush(&self) -> anyhow::Result<()> {
        let (done, completed) = tokio::sync::oneshot::channel();
        self.inner
            .tx
            .send(WorkerMsg::Barrier(done))
            .map_err(|error| anyhow::anyhow!("audio worker unavailable during command: {error}"))?;
        tokio::time::timeout(Duration::from_secs(5), completed).await??;
        Ok(())
    }

    pub(crate) async fn stop_confirmed(&self) -> anyhow::Result<()> {
        self.stop();
        self.flush().await?;
        let state = self.state();
        anyhow::ensure!(
            !state.playing && state.source.is_none() && state.error.is_none(),
            "audio stop failed"
        );
        Ok(())
    }

    fn send(&self, message: WorkerMsg, operation: &str) {
        if let Err(e) = self.inner.tx.send(message) {
            let (source, generation) = self.inner.control.snapshot();
            self.inner.control.fail_request(
                &self.inner.state,
                source.as_deref(),
                generation,
                format!("audio worker unavailable during {operation}: {e}"),
            );
        }
    }

    /// Publishes a request-side error without opening a source, stopping stale playback first.
    pub fn reject(&self, why: impl Into<String>) {
        self.inner.control.reject(&self.inner.state, why.into());
    }

    pub fn state(&self) -> AudioState {
        self.inner.control.state(&self.inner.state)
    }
}

impl Default for Audio {
    fn default() -> Self {
        Audio::new()
    }
}

/// A source as logs and failure messages show it. Paid streams carry their key in the URL
/// (`?listen_key=`, `user:pass@`), and the journal is kept and pasted into reports, so remote
/// sources lose userinfo, query and fragment. Paths pass unchanged.
pub(crate) fn loggable_source(source: &str) -> String {
    let Ok(mut url) = url::Url::parse(source) else {
        return source.to_owned();
    };
    if url.cannot_be_a_base() {
        return source.to_owned();
    }
    let hidden = !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some();
    if !hidden {
        return source.to_owned();
    }
    // Both setters fail only on a URL without a host; show none of such a URL.
    if url
        .set_username("")
        .and_then(|()| url.set_password(None))
        .is_err()
    {
        return "remote source (credentials hidden)".to_owned();
    }
    url.set_query(None);
    url.set_fragment(None);
    format!("{url} (credentials hidden)")
}

fn fail(state: &Arc<Mutex<AudioState>>, why: String) {
    tracing::warn!("audio: {why}");
    let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
    fail_state(&mut s, why);
}

fn fail_state(state: &mut AudioState, why: String) {
    state.playing = false;
    state.source = None;
    state.title = None;
    state.error = Some(why);
}

#[cfg(test)]
fn active_source(
    state: &Arc<Mutex<AudioState>>,
    source: &str,
    active_generation: Option<u64>,
    requested_generation: u64,
) -> bool {
    let current = state.lock().unwrap_or_else(|p| p.into_inner());
    active_generation == Some(requested_generation)
        && current.playing
        && current.source.as_deref() == Some(source)
}

fn wait_for_retry(
    pause: Duration,
    generation: u64,
    active: &AtomicU64,
    cancelled: Option<&AtomicBool>,
) -> bool {
    let mut left = pause;
    while !left.is_zero() {
        let sleep = left.min(RETRY_POLL);
        std::thread::sleep(sleep);
        if generation != active.load(Ordering::SeqCst)
            || cancelled.is_some_and(|cancel| cancel.load(Ordering::Acquire))
        {
            return false;
        }
        left = left.saturating_sub(sleep);
    }
    true
}

#[cfg(test)]
use queue::RING;
#[cfg(test)]
use ring::{Ring, enqueue_chunk};
#[cfg(test)]
pub(crate) use station::{
    Entry, Feed, Playlist, Reconnect, StreamConnector, local_title, supported_file,
};

#[cfg(test)]
use station_http::{Icy, StreamBody, stream_title};
#[cfg(test)]
pub(crate) use title::TitleSink;

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

#[cfg(test)]
mod orchestration_tests;

#[cfg(test)]
mod allocation_tests;
