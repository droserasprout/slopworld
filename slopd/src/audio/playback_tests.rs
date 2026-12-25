use super::*;
use crate::audio::test_support::{FakeOutput, FakeOutputState};
use std::time::Duration;

fn candidate() -> OpenedSource {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/silent.ogg");
    open(&source.to_string_lossy(), TitleSink::pending(None, 0)).unwrap()
}

fn output() -> FakeOutput {
    FakeOutput(Arc::new(FakeOutputState {
        opens: AtomicUsize::new(0),
        appends: AtomicUsize::new(0),
        volumes: std::sync::Mutex::new(Vec::new()),
    }))
}

#[test]
fn feeder_start_failure_does_not_change_output() {
    let output = output();
    let error = commit_with_spawn(candidate(), &output, 0.7, |_| {
        Err(std::io::Error::other("synthetic spawn failure"))
    })
    .err()
    .expect("startup fails");
    assert!(error.to_string().contains("starting the feeder"));
    assert_eq!(output.0.appends.load(Ordering::Acquire), 0);
    assert!(output.0.volumes.lock().unwrap().is_empty());
}

#[test]
fn cancellation_during_startup_discards_the_gated_feeder() {
    let output = output();
    let opened = candidate();
    let title = opened.title.clone();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let committed = commit_with_spawn(opened, &output, 0.7, |feed| {
        std::thread::spawn(move || {
            feed();
            done_tx.send(()).unwrap();
        });
        title.cancel();
        Ok(())
    })
    .unwrap();
    assert!(committed.is_none());
    done_rx.recv_timeout(Duration::from_secs(20)).unwrap();
    assert_eq!(output.0.appends.load(Ordering::Acquire), 0);
    assert!(output.0.volumes.lock().unwrap().is_empty());
}

#[test]
fn backend_failure_is_latched_but_recoverable_underruns_do_not_retire_output() {
    let health = OutputHealth::new();
    health.record(&cpal::StreamError::BufferUnderrun);
    assert!(!health.failed.load(Ordering::Acquire));
    for _ in 0..100 {
        health.record(&cpal::StreamError::BackendSpecific {
            err: cpal::BackendSpecificError {
                description: "POLLERR".into(),
            },
        });
    }
    health.record(&cpal::StreamError::BufferUnderrun);
    assert!(health.failed.load(Ordering::Acquire));
    assert_eq!(health.backend_underruns.load(Ordering::Relaxed), 2);
}

#[test]
fn unavailable_preferred_devices_fall_back_in_order() {
    let mut attempted = Vec::new();
    let (id, ()) = open_first_available(
        [("headphones".into(), 1), ("pulse".into(), 2)],
        || Some(("default".into(), 3)),
        |device| {
            attempted.push(device);
            if device < 3 {
                anyhow::bail!("server unavailable");
            }
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(id, "default");
    assert_eq!(attempted, [1, 2, 3]);
}

#[test]
fn successful_preferred_device_does_not_probe_default() {
    let mut attempted = Vec::new();
    let (id, ()) = open_first_available(
        [("headphones".into(), 1), ("pulse".into(), 2)],
        || panic!("default must not be queried after success"),
        |device| {
            attempted.push(device);
            if device == 1 {
                anyhow::bail!("headphones unavailable");
            }
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(id, "pulse");
    assert_eq!(attempted, [1, 2]);
}

#[test]
fn failed_devices_report_each_error_without_retrying_default_alias() {
    let mut attempted = Vec::new();
    let error = open_first_available(
        [("headphones".into(), 1), ("pulse".into(), 2)],
        || Some(("pulse".into(), 2)),
        |device| -> Result<()> {
            attempted.push(device);
            anyhow::bail!("failure {device}")
        },
    )
    .unwrap_err();
    assert_eq!(attempted, [1, 2]);
    let message = error.to_string();
    assert!(message.contains("headphones"));
    assert!(message.contains("failure 1"));
    assert!(message.contains("pulse"));
    assert!(message.contains("failure 2"));
}

#[test]
fn null_and_absent_default_devices_are_rejected() {
    for default in [None, Some(("null".into(), ()))] {
        let result = open_first_available(
            std::iter::empty::<(String, ())>(),
            || default,
            |()| -> Result<()> { panic!("null must never be opened") },
        );
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("no usable output device")
        );
    }
}

#[test]
fn committed_ring_and_feeder_retire_only_with_their_own_player() {
    use crate::audio::control::Control;
    use std::sync::Mutex;
    #[derive(Default)]
    struct HeldOutput(Mutex<Option<Box<dyn Source + Send>>>);
    impl AudioOutput for HeldOutput {
        fn append(&self, source: Box<dyn Source + Send>) {
            *self.0.lock().unwrap() = Some(source);
        }
        fn set_volume(&self, _: f32) {}
        fn play(&self) {}
    }
    let control = Arc::new(Control::new());
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/silent.ogg");
    let generation = control.play(source.to_str().unwrap());
    let title = TitleSink::pending_for(None, generation, control.clone());
    let opened = open(source.to_str().unwrap(), title).unwrap();
    let output = HeldOutput::default();
    let mut feeder = None;
    let committed = commit_with_spawn(opened, &output, 1.0, |work| {
        let other = Control::new();
        other.play("second");
        other.stop();
        feeder = Some(work);
        Ok(())
    })
    .unwrap();
    assert!(committed.is_some());
    assert_eq!(output.0.lock().unwrap().as_mut().unwrap().next(), Some(0.0));
    control.stop();
    assert_eq!(output.0.lock().unwrap().as_mut().unwrap().next(), None);
    // Release the accepted feeder after retirement; it must finish without decoding.
    feeder.unwrap()();
    // Retirement is not exhaustion: the worker must not publish an error for a stopped run.
    assert!(!committed.unwrap().end.drained());
}

fn samples(data: Vec<f32>, rate: u32) -> Box<dyn Source + Send> {
    Box::new(rodio::buffer::SamplesBuffer::new(
        rodio::ChannelCount::new(1).unwrap(),
        rodio::SampleRate::new(rate).unwrap(),
        data,
    ))
}

fn feed_fixture(
    first: Box<dyn Source + Send>,
    title: TitleSink,
) -> (FeedArgs, crate::audio::queue::Consumer) {
    let (tx, rx) = queue::channel(16);
    let format = AudioFormat {
        channels: first.channels(),
        rate: first.sample_rate(),
    };
    (
        FeedArgs {
            first,
            source: "test source".into(),
            playlist: None,
            format,
            tx,
            generation: title.generation,
            title,
            ready: Arc::new(AtomicBool::new(false)),
            queued: Arc::new(AtomicUsize::new(0)),
        },
        rx,
    )
}

#[test]
fn feeder_preserves_short_tails_across_reopen_errors_and_format_changes() {
    let (args, mut rx) = feed_fixture(
        samples(vec![0.25; CHUNK + 3], 8000),
        TitleSink::pending(None, 0),
    );
    let mut attempts = 0;
    let ended = feed_with_reopen(args, |_, _| {
        attempts += 1;
        match attempts {
            1 => Some(Err(anyhow!("temporarily unavailable"))),
            2 => Some(Ok(samples(vec![0.9; 7], 16000))),
            3 => Some(Ok(samples(vec![0.5; 5], 8000))),
            4 => None,
            _ => panic!("retry loop did not terminate"),
        }
    });
    assert_eq!(ended, FeedEnd::Retired);
    assert_eq!(attempts, 4);
    let chunks = rx.drain_chunks();
    assert_eq!(
        chunks.iter().map(Vec::len).collect::<Vec<_>>(),
        [CHUNK, 3, 5]
    );
    assert_eq!(chunks[0], vec![0.25; CHUNK]);
    assert_eq!(chunks[1], vec![0.25; 3]);
    assert_eq!(chunks[2], vec![0.5; 5]);
}

#[test]
fn cancellation_or_replacement_during_reopen_prevents_new_samples() {
    for replace in [false, true] {
        let title = TitleSink::pending(None, 0);
        let (args, mut rx) = feed_fixture(samples(vec![0.25; 3], 8000), title);
        let mut attempts = 0;
        let ended = feed_with_reopen(args, |_, title| {
            attempts += 1;
            if replace {
                title.current_generation.fetch_add(1, Ordering::SeqCst);
            } else {
                title.cancel();
            }
            Some(Ok(samples(vec![0.9; 7], 8000)))
        });
        assert_eq!(ended, FeedEnd::Retired);
        assert_eq!(attempts, 1);
        assert_eq!(rx.drain_chunks(), vec![vec![0.25; 3]]);
    }
}

#[test]
fn feeder_advances_playlist_then_finishes_when_no_playable_tracks_remain() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/silent.ogg");
    let decoded = super::super::station::open_file(&path).unwrap();
    let format = AudioFormat {
        channels: decoded.channels(),
        rate: decoded.sample_rate(),
    };
    let title = TitleSink::pending(None, 0);
    let (mut args, mut rx) = feed_fixture(
        Box::new(rodio::buffer::SamplesBuffer::new(
            format.channels,
            format.rate,
            vec![0.25; 3],
        )),
        title,
    );
    // A different format is skipped; the exhausted playlist must end, not reopen as a station.
    args.playlist = Some(Playlist::of_files(vec![
        path.with_extension("missing"),
        path,
    ]));
    args.format.rate = rodio::SampleRate::new(format.rate.get() + 1).unwrap();
    let ended = feed_with_reopen(args, |_, _| {
        panic!("playlist must not use station recovery")
    });
    // The worker turns this into a failed request once the ring drains (SW-234).
    assert_eq!(ended, FeedEnd::Exhausted);
    assert_eq!(rx.drain_chunks(), vec![vec![0.25; 3]]);
}

#[test]
fn feeder_delivers_next_playlist_track_after_a_short_first_track() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/silent.ogg");
    let decoded = super::super::station::open_file(&path).unwrap();
    let format = AudioFormat {
        channels: decoded.channels(),
        rate: decoded.sample_rate(),
    };
    let title = TitleSink::pending(None, 0);
    let (mut args, mut rx) = feed_fixture(
        Box::new(rodio::buffer::SamplesBuffer::new(
            format.channels,
            format.rate,
            vec![0.25; 3],
        )),
        title.clone(),
    );
    args.playlist = Some(Playlist::of_files(vec![path]));
    let feeder = std::thread::spawn(move || {
        feed_with_reopen(args, |_, _| panic!("playlist must not reopen as a station"))
    });
    let first = rx.recv_timeout(Duration::from_secs(20));
    let second = rx.recv_timeout(Duration::from_secs(20));
    title.cancel();
    drop(rx);
    feeder.join().unwrap();
    assert_eq!(first.unwrap(), vec![0.25; 3]);
    assert!(!second.unwrap().is_empty());
}

#[test]
fn retirement_during_output_io_discards_ring_and_releases_gated_feeder() {
    struct RetiringOutput {
        title: TitleSink,
        replace: bool,
        during_append: bool,
        ring: std::sync::Mutex<Option<Box<dyn Source + Send>>>,
    }
    impl RetiringOutput {
        fn retire(&self) {
            if self.replace {
                self.title.current_generation.fetch_add(1, Ordering::SeqCst);
            } else {
                self.title.cancel();
            }
        }
    }
    impl AudioOutput for RetiringOutput {
        fn set_volume(&self, _: f32) {}
        fn append(&self, source: Box<dyn Source + Send>) {
            *self.ring.lock().unwrap() = Some(source);
            if self.during_append {
                self.retire();
            }
        }
        fn play(&self) {
            if !self.during_append {
                self.retire();
            }
        }
    }
    for replace in [false, true] {
        for during_append in [false, true] {
            let opened = candidate();
            let output = RetiringOutput {
                title: opened.title.clone(),
                replace,
                during_append,
                ring: std::sync::Mutex::new(None),
            };
            let (done_tx, done_rx) = std::sync::mpsc::channel();
            let result = commit_with_spawn(opened, &output, 0.5, |feed| {
                std::thread::spawn(move || {
                    feed();
                    done_tx.send(()).unwrap();
                });
                Ok(())
            })
            .unwrap();
            assert!(result.is_none());
            done_rx.recv_timeout(Duration::from_secs(20)).unwrap();
            assert_eq!(output.ring.lock().unwrap().as_mut().unwrap().next(), None);
        }
    }
}

/// Exercise both Linux sound-server bridges with the production decoder/queue/mixer.
/// Run explicitly with pw-profiler alongside it: graph xruns need not reach CPAL.
/// Muted output keeps this diagnostic from playing a second audible soundtrack.
#[test]
#[ignore = "requires live sound servers; observe their graph errors with pw-profiler"]
fn compares_sound_server_bridges() {
    let host = cpal::default_host();
    let devices: Vec<_> = host.output_devices().unwrap().collect();
    let source = std::env::var("SLOPD_AUDIO_TEST_SOURCE")
        .expect("set SLOPD_AUDIO_TEST_SOURCE to an audio file, directory or stream URL");
    let mut runs = Vec::new();
    for id in ["pipewire", "pulse"] {
        let device = devices.iter().find(|d| pcm_id(d) == id).unwrap().clone();
        let health = Arc::new(OutputHealth::new());
        let title = TitleSink::pending(None, 0);
        let opened = open(&source, title.clone()).unwrap();
        let sink = open_formatted_device(&device, &health, Some(opened.format)).unwrap();
        let output = RodioOutput {
            id: "test".into(),
            _sink: sink,
            volume: Arc::new(AtomicU32::new(0.0f32.to_bits())),
            health,
        };
        assert!(commit(opened, &output, 0.0).unwrap().is_some());
        runs.push((id, output, title));
    }
    println!("bridge diagnostic ready: pid={}", std::process::id());
    std::thread::sleep(Duration::from_secs(60));
    for (id, output, title) in &runs {
        title.cancel();
        println!(
            "{id}: backend_underruns={} source_underruns={} failed={}",
            output.health.backend_underruns.load(Ordering::Relaxed),
            output.health.source_underruns.load(Ordering::Relaxed),
            output.failed(),
        );
    }
}

#[test]
fn output_preferences_fall_back_without_using_null_or_repeating_devices() {
    use crate::config::{AudioBackend, AudioOutputSettings};
    let settings = AudioOutputSettings {
        backend: AudioBackend::Pulse,
        device: "headphones".into(),
    };
    assert_eq!(preferred_ids(&settings), ["headphones", "pulse", "default"]);
    let mut attempts = Vec::new();
    let (id, ()) = open_first_available(
        preferred_ids(&settings)
            .into_iter()
            .map(|id| (id.clone(), id)),
        || Some(("default".into(), "default".into())),
        |id| {
            attempts.push(id.clone());
            if id == "default" {
                Ok(())
            } else {
                Err(anyhow!("unavailable"))
            }
        },
    )
    .unwrap();
    assert_eq!(id, "default");
    assert_eq!(attempts, ["headphones", "pulse", "default"]);
    let settings = AudioOutputSettings {
        backend: AudioBackend::Default,
        device: "null".into(),
    };
    assert_eq!(preferred_ids(&settings), ["default", "pulse"]);
    assert_eq!(preferred_ids(&AudioOutputSettings::default()), SERVER_PCMS);
}

#[test]
fn source_format_is_preferred_and_only_rejection_uses_device_default() {
    let format = AudioFormat {
        channels: rodio::ChannelCount::new(1).unwrap(),
        rate: rodio::SampleRate::new(22050).unwrap(),
    };
    let mut attempts = Vec::new();
    open_with_format_fallback(Some(format), |requested| {
        attempts.push(requested);
        Ok(())
    })
    .unwrap();
    assert_eq!(attempts, [Some(format)]);
    attempts.clear();
    open_with_format_fallback(Some(format), |requested| {
        attempts.push(requested);
        anyhow::ensure!(requested.is_none(), "unsupported format");
        Ok(())
    })
    .unwrap();
    assert_eq!(attempts, [Some(format), None]);
    let error =
        open_with_format_fallback::<()>(Some(format), |_| anyhow::bail!("unavailable device"))
            .unwrap_err();
    assert!(error.to_string().contains("unavailable device"));
}

#[test]
fn output_buffer_duration_stays_bounded_across_source_rates() {
    for rate in [8000, 22050, 44100, 48000, 96000, 192000] {
        let frames = output_buffer_frames(rodio::SampleRate::new(rate).unwrap());
        let milliseconds = f64::from(frames) * 1000.0 / f64::from(rate);
        assert!(
            (33.0..=67.0).contains(&milliseconds),
            "{rate}: {milliseconds} ms"
        );
    }
    assert_eq!(
        output_buffer_frames(rodio::SampleRate::new(22050).unwrap()),
        1024
    );
}

#[test]
fn direct_pipewire_is_never_opened_even_when_explicit_or_default() {
    let settings = AudioOutputSettings {
        device: "pipewire".into(),
        ..AudioOutputSettings::default()
    };
    assert_eq!(preferred_ids(&settings), ["pulse", "default"]);
    let mut attempted = Vec::new();
    let (id, ()) = open_first_available(
        [("pipewire".into(), 1), ("pulse".into(), 2)],
        || panic!("Pulse succeeds"),
        |device| {
            attempted.push(device);
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(id, "pulse");
    assert_eq!(attempted, [2]);
    let error = open_first_available(
        [],
        || Some(("pipewire".into(), ())),
        |()| -> Result<()> { panic!("direct PipeWire must not open") },
    )
    .unwrap_err();
    assert!(error.to_string().contains("no usable output device"));
}

#[tokio::test]
async fn host_probe_runs_once_per_window_for_concurrent_callers() {
    static PROBES: AtomicUsize = AtomicUsize::new(0);
    fn probe() -> bool {
        PROBES.fetch_add(1, Ordering::AcqRel);
        true
    }
    let cache = HostProbeCache::new(Duration::from_secs(3600));
    let results = futures::future::join_all((0..8).map(|_| cache.get(probe))).await;
    assert!(results.into_iter().all(|available| available));
    assert!(cache.get(probe).await);
    assert_eq!(
        PROBES.load(Ordering::Acquire),
        1,
        "a connect burst probes once"
    );

    static EXPIRED: AtomicUsize = AtomicUsize::new(0);
    fn counted() -> bool {
        EXPIRED.fetch_add(1, Ordering::AcqRel);
        false
    }
    let expired = HostProbeCache::new(Duration::ZERO);
    assert!(!expired.get(counted).await);
    assert!(!expired.get(counted).await);
    assert_eq!(
        EXPIRED.load(Ordering::Acquire),
        2,
        "an expired result is probed again"
    );
}
