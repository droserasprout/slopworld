//! Playback output, feeder pacing, and the callback-safe sample ring.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::sync_channel;

use anyhow::{Context, Result, anyhow};
use rodio::cpal::traits::{DeviceTrait, HostTrait};
use rodio::{Source, cpal};

use super::REOPEN_PAUSE;
use super::health::OutputHealth;
use super::output_source::OutputSource;
use super::queue::{self, CHUNK, Producer, RING};
use super::ring::{FinishedOnDrop, Ring, enqueue_chunk};
use super::station::{AudioFormat, Playlist, TitleSink, next_playlist_source, open_source};
use crate::config::{AudioBackend, AudioOutputSettings};

const PREFILL_SECS: usize = 1;

/// ALSA PCM devices for sound servers, in preference order.
/// cpal uses ALSA on Linux. These PCM plugins connect it to sound servers such as PipeWire.
const SERVER_PCMS: [&str; 2] = ["pulse", "default"];

/// ALSA's `null` PCM accepts and discards every sample, so selecting it looks like playback
/// with no sound. Never use it as a fallback.
const NULL_PCM: &str = "null";

/// Interface between command handling and rodio.
/// Tests use a simulated mixer to check source generations. Production delegates to the rodio player.
pub(crate) trait AudioOutput: Send + Sync {
    fn device_id(&self) -> Option<String> {
        None
    }
    fn append(&self, source: Box<dyn Source + Send>);
    fn set_volume(&self, volume: f32);
    fn play(&self);
    fn source_underruns(&self) -> Arc<AtomicUsize> {
        Arc::new(AtomicUsize::new(0))
    }
    fn report_underruns(&self) {}
    /// Backend failures require a fresh device; ordinary recovered xruns do not.
    fn failed(&self) -> bool {
        false
    }
}

pub(crate) trait OutputFactory: Send + Sync {
    fn open(
        &self,
        settings: &AudioOutputSettings,
        excluded: &[String],
        format: AudioFormat,
    ) -> Result<Box<dyn AudioOutput>>;
}

pub(crate) struct RodioOutputFactory;

impl OutputFactory for RodioOutputFactory {
    fn open(
        &self,
        settings: &AudioOutputSettings,
        excluded: &[String],
        format: AudioFormat,
    ) -> Result<Box<dyn AudioOutput>> {
        let health = Arc::new(OutputHealth::new());
        let (id, sink) = open_device_with_health(&health, settings, excluded, Some(format))?;
        Ok(Box::new(RodioOutput {
            _sink: sink,
            id,
            volume: Arc::new(AtomicU32::new(1.0f32.to_bits())),
            health,
        }))
    }
}

struct RodioOutput {
    id: String,
    _sink: rodio::MixerDeviceSink,
    volume: Arc<AtomicU32>,
    health: Arc<OutputHealth>,
}

impl AudioOutput for RodioOutput {
    fn device_id(&self) -> Option<String> {
        Some(self.id.clone())
    }
    fn source_underruns(&self) -> Arc<AtomicUsize> {
        self.health.source_underruns.clone()
    }

    fn report_underruns(&self) {
        self.health.report();
    }

    fn failed(&self) -> bool {
        self.health.failed.load(Ordering::Acquire)
    }

    fn append(&self, source: Box<dyn Source + Send>) {
        self._sink
            .mixer()
            .add(OutputSource::new(source, self.volume.clone()));
    }

    fn set_volume(&self, volume: f32) {
        self.volume.store(volume.to_bits(), Ordering::Relaxed);
    }

    fn play(&self) {}
}

/// Return the ALSA PCM ID, such as `pipewire`, `pulse`, `default`, or `null`.
/// Match devices by ID instead of display names such as PipeWire Sound Server.
fn pcm_id(device: &cpal::Device) -> String {
    device
        .id()
        .map(|cpal::DeviceId(_, id)| id)
        .unwrap_or_default()
}

/// Prefer named server PCMs because `open_default_sink` can select `null`.
/// Reject `null` because it discards audio.
fn open_device_with_health(
    health: &Arc<OutputHealth>,
    settings: &AudioOutputSettings,
    excluded: &[String],
    format: Option<AudioFormat>,
) -> Result<(String, rodio::MixerDeviceSink)> {
    let host = cpal::default_host();

    let named: Vec<(String, cpal::Device)> = host
        .output_devices()
        .map(|ds| ds.map(|d| (pcm_id(&d), d)).collect())
        .unwrap_or_default();

    let preferred = preferred_ids(settings)
        .into_iter()
        .filter(|id| !excluded.contains(id))
        .filter_map(|want| named.iter().find(|(id, _)| id == &want).cloned());
    let (id, sink) = open_first_available(
        preferred,
        || {
            host.default_output_device()
                .map(|device| (pcm_id(&device), device))
                .filter(|(id, _)| !excluded.contains(id))
        },
        |device| open_formatted_device(&device, health, format),
    )?;

    tracing::info!(
        device = id,
        source_format = ?format,
        output_rate = sink.config().sample_rate().get(),
        output_channels = sink.config().channel_count().get(),
        "audio: output opened"
    );
    Ok((id, sink))
}

/// Explicit devices lead the backend fallback policy; automatic prefers sound servers.
pub(crate) fn preferred_ids(settings: &AudioOutputSettings) -> Vec<String> {
    let mut ids = Vec::new();
    if !settings.device.is_empty() && supported_pcm(&settings.device) {
        ids.push(settings.device.clone());
    }
    let backends: &[&str] = match settings.backend {
        AudioBackend::Auto | AudioBackend::Pulse => &SERVER_PCMS,
        AudioBackend::Default => &["default", "pulse"],
    };
    ids.extend(backends.iter().map(|id| (*id).to_owned()));
    ids
}

/// Try the decoded format before the device default. Server PCMs can resample directly
/// to their graph; physical PCMs may need Rodio's supported-format fallback.
fn open_formatted_device(
    device: &cpal::Device,
    health: &Arc<OutputHealth>,
    format: Option<AudioFormat>,
) -> Result<rodio::MixerDeviceSink> {
    open_with_format_fallback(format, |requested| {
        let mut builder = rodio::DeviceSinkBuilder::from_device(device.clone())?;
        if let Some(format) = requested {
            builder = builder
                .with_sample_rate(format.rate)
                .with_channels(format.channels)
                // Do not retain the frame count calculated for CPAL's default rate.
                .with_buffer_size(cpal::BufferSize::Fixed(output_buffer_frames(format.rate)));
        }
        let health = health.clone();
        builder
            .with_error_callback(move |error| health.record(&error))
            .open_stream()
            .map_err(anyhow::Error::from)
    })
}

fn output_buffer_frames(rate: rodio::SampleRate) -> u32 {
    // Approximately 50 ms, rounded to the nearest power of two, like Rodio's default.
    let frames = (rate.get() / 20).max(1);
    let upper = frames.next_power_of_two();
    let lower = (upper / 2).max(1);
    if frames - lower < upper - frames {
        lower
    } else {
        upper
    }
}

fn open_with_format_fallback<T>(
    format: Option<AudioFormat>,
    mut open: impl FnMut(Option<AudioFormat>) -> Result<T>,
) -> Result<T> {
    if let Some(format) = format {
        match open(Some(format)) {
            Ok(output) => return Ok(output),
            Err(error) => {
                tracing::warn!(?format, %error, "audio: source format unavailable; trying device default")
            }
        }
    }
    open(None)
}

// Direct PipeWire ties this client to every graph deadline, even with a large ALSA
// buffer. Pulse supplies server-side buffering; PipeWire desktops expose it through
// pipewire-pulse. Exclude the direct PCM even from saved selections/default IDs.
fn supported_pcm(id: &str) -> bool {
    id != NULL_PCM && id != "pipewire"
}

/// Probe output configurations without starting a stream. ALSA may advertise a default
/// or Pulse PCM on a host without a physical device or a running sound server.
pub(crate) fn host_output_available() -> bool {
    let host = cpal::default_host();
    host.output_devices()
        .into_iter()
        .flatten()
        .chain(host.default_output_device())
        .any(|device| supported_pcm(&pcm_id(&device)) && device.default_output_config().is_ok())
}

/// Reuse a host output probe this long. Connect and capability-request bursts (daemon restart,
/// many tabs, agent sockets) then pay for one probe, and a plugged-in device or started sound
/// server still shows up within the window.
const HOST_PROBE_TTL: std::time::Duration = std::time::Duration::from_secs(30);

static HOST_PROBE: HostProbeCache = HostProbeCache::new(HOST_PROBE_TTL);

/// Cached [`host_output_available`] for capability snapshots. The probe opens PCMs (and may
/// connect to the sound server), so it runs on a blocking thread, at most once per window.
pub(crate) async fn host_output_available_cached() -> bool {
    HOST_PROBE.get(host_output_available).await
}

/// One probe result with its time. The async lock is held across the blocking probe so
/// concurrent callers at expiry wait for one probe instead of starting their own; nothing
/// else is locked while it is held.
pub(super) struct HostProbeCache {
    ttl: std::time::Duration,
    last: tokio::sync::Mutex<Option<(std::time::Instant, bool)>>,
}

impl HostProbeCache {
    pub(super) const fn new(ttl: std::time::Duration) -> Self {
        Self {
            ttl,
            last: tokio::sync::Mutex::const_new(None),
        }
    }

    pub(super) async fn get(&self, probe: fn() -> bool) -> bool {
        let mut last = self.last.lock().await;
        if let Some((at, available)) = *last
            && at.elapsed() < self.ttl
        {
            return available;
        }
        // A panicking probe reports no output, as a failed probe does.
        let available = tokio::task::spawn_blocking(probe).await.unwrap_or(false);
        *last = Some((std::time::Instant::now(), available));
        available
    }
}

/// Enumerate host PCM outputs without opening streams or changing routing.
pub(crate) fn output_devices() -> Result<Vec<(String, String)>> {
    let host = cpal::default_host();
    let mut devices = Vec::new();
    for device in host.output_devices()? {
        let id = pcm_id(&device);
        if id.is_empty()
            || !supported_pcm(&id)
            || devices.iter().any(|(existing, _)| existing == &id)
        {
            continue;
        }
        let name = device
            .description()
            .map(|description| description.name().to_owned())
            .unwrap_or_else(|_| id.clone());
        devices.push((id, name));
    }
    Ok(devices)
}

/// Enumeration only identifies candidates; a device is usable only after its stream opens.
/// Try the default last, excluding null and already attempted PCM IDs.
fn open_first_available<D, O>(
    preferred: impl IntoIterator<Item = (String, D)>,
    default: impl FnOnce() -> Option<(String, D)>,
    mut open: impl FnMut(D) -> Result<O>,
) -> Result<(String, O)> {
    let mut attempted = Vec::new();
    let mut failures = Vec::new();
    for (id, device) in preferred
        .into_iter()
        .chain(std::iter::once_with(default).flatten())
    {
        if !supported_pcm(&id) || attempted.contains(&id) {
            continue;
        }
        attempted.push(id.clone());
        match open(device) {
            Ok(output) => return Ok((id, output)),
            Err(error) => failures.push(format!("{id:?}: {error:#}")),
        }
    }
    if failures.is_empty() {
        return Err(anyhow!(
            "no usable output device (excluding null and direct PipeWire)"
        ));
    }
    Err(anyhow!("opening output devices: {}", failures.join("; ")))
}

/// The result of source opening and decoder probing. It contains no output-side effects: the
/// command worker can discard it after a replacement or stop without ever appending stale audio.
pub(crate) struct OpenedSource {
    pub(crate) source: String,
    pub(crate) first: Box<dyn Source + Send>,
    pub(crate) playlist: Option<Playlist>,
    pub(crate) format: AudioFormat,
    pub(crate) title: TitleSink,
}

pub(crate) struct CommittedSource {
    pub(crate) title: TitleSink,
    pub(crate) end: RunEnd,
}

/// How a feeder stopped. Retirement (cancel, replacement, closed ring) is owned by whoever
/// retired the run; exhaustion means the source itself has nothing left to play.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum FeedEnd {
    Retired,
    Exhausted,
}

/// The worker's view of a committed run's terminal exhaustion. The feeder latches it when the
/// source has nothing left (or the feeder unwinds); the run is over once the ring has drained.
#[derive(Clone)]
pub(crate) struct RunEnd {
    exhausted: Arc<AtomicBool>,
    queued: Arc<AtomicUsize>,
}

impl RunEnd {
    #[cfg(test)]
    pub(crate) fn new(exhausted: Arc<AtomicBool>, queued: Arc<AtomicUsize>) -> Self {
        Self { exhausted, queued }
    }

    pub(crate) fn drained(&self) -> bool {
        self.exhausted.load(Ordering::Acquire) && self.queued.load(Ordering::Acquire) == 0
    }
}

/// Latches exhaustion unless the feeder reports retirement, so a panic also ends the run.
struct ExhaustedUnlessRetired {
    exhausted: Arc<AtomicBool>,
    retired: bool,
}

impl Drop for ExhaustedUnlessRetired {
    fn drop(&mut self) {
        if !self.retired {
            self.exhausted.store(true, Ordering::Release);
        }
    }
}

/// Opens the source and probes its decoder away from the command worker. The title sink remains
/// pending until `commit` has appended the corresponding ring. A directory or a remote m3u
/// becomes a playlist whose first playable entry fixes the ring's format.
pub(crate) fn open(source: &str, title: TitleSink) -> Result<OpenedSource> {
    let mut playlist = if Path::new(source).is_dir() {
        Some(Playlist::from_dir(Path::new(source))?)
    } else if super::m3u::is_playlist_url(source) {
        // Entries inherit the catalog URL's reach: the upstream chose them, not root.
        Some(Playlist::remote(
            super::m3u::fetch(source, title.cancelled.clone())?,
            super::station_reach::Reach::of_station(source),
        ))
    } else {
        None
    };
    // Queue the first track's title before the feeder can advance. Activation publishes
    // the most recent pending title, so a fast playlist cannot be overwritten by this one.
    let first = match playlist.as_mut() {
        Some(playlist) => playlist
            .open_next(None, &title)
            .ok_or_else(|| anyhow!("no playable entries in {source}"))?,
        None => open_source(source, &title)?,
    };
    let format = AudioFormat {
        channels: first.channels(),
        rate: first.sample_rate(),
    };

    Ok(OpenedSource {
        source: source.to_string(),
        first,
        playlist,
        format,
        title,
    })
}

/// Commits an opened source to the output only while its generation is still current. The ring
/// carries the same generation, so a concurrent replacement also retires it at the callback.
pub(crate) fn commit(
    opened: OpenedSource,
    output: &dyn AudioOutput,
    volume: f32,
) -> Result<Option<CommittedSource>> {
    commit_with_spawn(opened, output, volume, |feed| {
        std::thread::Builder::new()
            .name("slopd audio feed".into())
            .spawn(feed)
            .map(|_| ())
    })
}

// Startup is fallible; output publication is deferred until a feeder exists. The gate prevents
// decoding or title updates before append, and drops the prepared feeder on stale work or unwind.
fn commit_with_spawn(
    opened: OpenedSource,
    output: &dyn AudioOutput,
    volume: f32,
    spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()>,
) -> Result<Option<CommittedSource>> {
    let OpenedSource {
        source,
        first,
        playlist,
        format,
        title,
    } = opened;
    let generation = title.generation;
    if generation != title.current_generation.load(Ordering::SeqCst) {
        return Ok(None);
    }

    let (tx, rx) = queue::channel(RING);
    let ready = Arc::new(AtomicBool::new(false));
    let queued = Arc::new(AtomicUsize::new(0));
    let prefill_samples =
        format.rate.get() as usize * format.channels.get() as usize * PREFILL_SECS;
    let finished = Arc::new(AtomicBool::new(false));
    let ring = Ring {
        rx,
        held: [0.0; CHUNK],
        held_len: 0,
        underruns: output.source_underruns(),
        at: 0,
        channels: format.channels,
        rate: format.rate,
        generation,
        current_generation: title.current_generation.clone(),
        cancelled: title.cancelled.clone(),
        ready: ready.clone(),
        finished: finished.clone(),
        queued: queued.clone(),
        prefill_samples,
    };
    let feed_title = title.clone();
    let exhausted = Arc::new(AtomicBool::new(false));
    let end = RunEnd {
        exhausted: exhausted.clone(),
        queued: queued.clone(),
    };
    let (start_tx, start_rx) = sync_channel(1);
    spawn(Box::new(move || {
        let _finished_on_exit = FinishedOnDrop(finished);
        if start_rx.recv().is_ok() {
            let mut exhausted = ExhaustedUnlessRetired {
                exhausted,
                retired: false,
            };
            let ended = feed(FeedArgs {
                first,
                source,
                playlist,
                format,
                tx,
                generation,
                title: feed_title,
                ready,
                queued,
            });
            exhausted.retired = ended == FeedEnd::Retired;
        }
    }))
    .context("starting the feeder")?;

    // Replacement while starting the feeder discards both the ring and the gated feeder.
    if generation != title.current_generation.load(Ordering::SeqCst)
        || title.cancelled.load(Ordering::Acquire)
    {
        return Ok(None);
    }
    output.set_volume(volume);
    output.append(Box::new(ring));
    output.play();
    // Replacement during output I/O is handled by the ring's generation check; never start
    // decoding a candidate that has already been retired.
    if generation != title.current_generation.load(Ordering::SeqCst)
        || title.cancelled.load(Ordering::Acquire)
    {
        return Ok(None);
    }
    start_tx
        .send(())
        .context("feeder exited before output commit")?;
    Ok(Some(CommittedSource { title, end }))
}

// The feeder owns its inputs so the audio thread can run independently of the caller.
struct FeedArgs {
    first: Box<dyn Source + Send>,
    source: String,
    playlist: Option<Playlist>,
    format: AudioFormat,
    tx: Producer,
    generation: u64,
    title: TitleSink,
    ready: Arc<AtomicBool>,
    queued: Arc<AtomicUsize>,
}

/// Decode audio into the ring buffer until the source ends.
/// Repeat files, advance through randomized directory playlists, and reconnect interrupted stations.
/// Retry until a new run replaces this run or the ring consumer closes; only a playlist with no
/// playable entry left is exhausted.
fn feed(args: FeedArgs) -> FeedEnd {
    feed_with_reopen(args, |source, title| {
        super::wait_for_retry(
            REOPEN_PAUSE,
            title.generation,
            &title.current_generation,
            Some(&title.cancelled),
        )
        .then(|| open_source(source, title))
    })
}

// Keep retry timing and source opening injectable while testing the real feeder loop.
#[expect(
    clippy::expect_used,
    reason = "the playlist branch is entered only when a playlist is present"
)]
#[expect(
    clippy::indexing_slicing,
    reason = "len advances to CHUNK then resets; the final tail is bounded by CHUNK"
)]
fn feed_with_reopen(
    args: FeedArgs,
    mut reopen: impl FnMut(&str, &TitleSink) -> Option<Result<Box<dyn Source + Send>>>,
) -> FeedEnd {
    let FeedArgs {
        first,
        source,
        mut playlist,
        format,
        mut tx,
        generation,
        title,
        ready,
        queued,
    } = args;
    let prefill_samples =
        format.rate.get() as usize * format.channels.get() as usize * PREFILL_SECS;
    let mut current = Some(first);

    loop {
        if title.cancelled.load(Ordering::Acquire)
            || generation != title.current_generation.load(Ordering::SeqCst)
        {
            return FeedEnd::Retired;
        }
        let decoded = match current.take() {
            Some(d) => d,
            None if playlist.is_some() => {
                match next_playlist_source(
                    playlist.as_mut().expect("playlist checked above"),
                    format,
                    &title,
                ) {
                    Some(decoded) => decoded,
                    None => {
                        tracing::warn!("audio: no playable files remain in {source}");
                        return FeedEnd::Exhausted;
                    }
                }
            }
            None => {
                // Ordinary HTTP body breaks are repaired below the decoder by `Reconnect`.
                // Reaching here means the decoder itself stopped, so do not rebuild it in a
                // tight loop and repeatedly play a relay's connection-opening buffer.
                tracing::warn!("Audio decoder for {source} ended. Rebuilding after a pause.");
                let Some(reopened) = reopen(&source, &title) else {
                    return FeedEnd::Retired;
                };
                match reopened {
                    Ok(d) if d.channels() == format.channels && d.sample_rate() == format.rate => d,
                    Ok(_) => {
                        // Keep the ring alive while a station changes encoders or a local file
                        // is replaced. Playing it through the old shape would be wrong, but
                        // dropping the selected source is worse. The next retry may match.
                        tracing::warn!(
                            "Audio source {source} returned in another format. Retrying."
                        );
                        continue;
                    }
                    Err(e) => {
                        tracing::debug!("audio: reopening {source}: {e:#}");
                        continue;
                    }
                }
            }
        };

        let mut chunk = [0.0; CHUNK];
        let mut len = 0;
        for sample in decoded {
            if title.cancelled.load(Ordering::Acquire)
                || generation != title.current_generation.load(Ordering::SeqCst)
            {
                return FeedEnd::Retired;
            }
            chunk[len] = sample;
            len += 1;
            if len < CHUNK {
                continue;
            }
            // Wait when the ring buffer is full to limit downloads to the playback rate.
            if !enqueue_chunk(&mut tx, &chunk, &ready, &queued, prefill_samples, &title) {
                return FeedEnd::Retired;
            }
            len = 0;
        }

        // A dropped connection or a short local file can end between chunk boundaries. Keep
        // the tail instead of throwing it away before the reconnect or playlist handoff.
        if len > 0
            && !enqueue_chunk(
                &mut tx,
                &chunk[..len],
                &ready,
                &queued,
                prefill_samples,
                &title,
            )
        {
            return FeedEnd::Retired;
        }
    }
}

#[cfg(test)]
#[path = "playback_tests.rs"]
mod tests;
