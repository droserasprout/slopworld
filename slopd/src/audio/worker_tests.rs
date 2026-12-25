use super::*;
use crate::audio::control::SourceRequirement;
use crate::audio::test_support::{FakeOutputFactory, FakeOutputState};
use std::sync::atomic::AtomicUsize;

#[test]
fn failed_opener_start_clears_the_pending_identity_and_allows_retry() {
    let (tx, rx) = std::sync::mpsc::channel();
    let state = Arc::new(Mutex::new(AudioState::default()));
    let control = Arc::new(Control::new());
    let generation = 0;
    control
        .publish_current(&state, generation, SourceRequirement::None, |request, _| {
            request.source = Some("fixture".into());
        })
        .unwrap();
    let title = station::TitleSink::pending_for(Some(state.clone()), generation, control.clone());
    let cancel = title.cancelled.clone();
    control
        .publish_current(
            &state,
            generation,
            SourceRequirement::Exact("fixture"),
            |request, _| {
                request.cancel = Some(cancel.clone());
            },
        )
        .unwrap();
    let factory = Arc::new(FakeOutputFactory(Arc::new(FakeOutputState {
        opens: AtomicUsize::new(0),
        appends: AtomicUsize::new(0),
        volumes: Mutex::new(Vec::new()),
    })));
    let mut worker = AudioWorker {
        state: state.clone(),
        control: control.clone(),
        tx: tx.clone(),
        factory: factory.clone(),
        output: None,
        output_format: None,
        idle_since: None,
        source: SourcePhase::Opening(SourceRun {
            source: "fixture".into(),
            generation,
            cancel: cancel.clone(),
        }),
        recovery: OutputRecovery::default(),
        settings: AudioOutputSettings::default(),
    };
    spawn_open_with(
        OpenRequest {
            source: "fixture".into(),
            generation,
            title,
            output: None,
            output_format: None,
            settings: AudioOutputSettings::default(),
            excluded: Vec::new(),
        },
        factory,
        &tx,
        |_| Err(std::io::Error::other("synthetic opener failure")),
    );
    worker.handle(rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap());
    assert!(worker.source.opening().is_none());
    assert_eq!(control.snapshot(), (None, generation));
    assert!(cancel.load(Ordering::Acquire));
    assert!(
        state
            .lock()
            .unwrap()
            .error
            .as_deref()
            .unwrap()
            .contains("synthetic opener failure")
    );
    // No source remains to trigger AlreadyPending or reuse a failed generation on the next play.
    assert!(!control.is_current("fixture", generation));
}

struct BrokenOutput(Arc<AtomicUsize>);

impl Drop for BrokenOutput {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::AcqRel);
    }
}

impl AudioOutput for BrokenOutput {
    fn append(&self, _: Box<dyn rodio::Source + Send>) {}
    fn set_volume(&self, _: f32) {}
    fn play(&self) {}
    fn device_id(&self) -> Option<String> {
        Some("default".into())
    }
    fn failed(&self) -> bool {
        true
    }
}

fn recovering_worker() -> (AudioWorker, Receiver<WorkerMsg>, Arc<AtomicUsize>) {
    let (tx, rx) = std::sync::mpsc::channel();
    let state = Arc::new(Mutex::new(AudioState::default()));
    let control = Arc::new(Control::new());
    let generation = 0;
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata/silent.ogg")
        .to_string_lossy()
        .into_owned();
    control
        .publish_current(
            &state,
            generation,
            SourceRequirement::None,
            |request, current| {
                request.source = Some(source.clone());
                current.source = Some(source);
                current.playing = true;
            },
        )
        .unwrap();
    let dropped = Arc::new(AtomicUsize::new(0));
    let worker = AudioWorker {
        state,
        control: control.clone(),
        tx,
        factory: Arc::new(FakeOutputFactory(Arc::new(FakeOutputState {
            opens: AtomicUsize::new(0),
            appends: AtomicUsize::new(0),
            volumes: Mutex::new(Vec::new()),
        }))),
        output: Some(Box::new(BrokenOutput(dropped.clone()))),
        output_format: None,
        idle_since: None,
        source: SourcePhase::Playing(
            SourceRun {
                source: control.snapshot().0.unwrap(),
                generation,
                cancel: Arc::new(AtomicBool::new(false)),
            },
            RunEnd::new(
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicUsize::new(0)),
            ),
        ),
        recovery: OutputRecovery::default(),
        settings: AudioOutputSettings::default(),
    };
    (worker, rx, dropped)
}

#[test]
fn backend_failure_retires_output_then_reopens_current_source_and_volume() {
    let (mut worker, rx, dropped) = recovering_worker();
    let SourcePhase::Playing(run, _) = &worker.source else {
        panic!("fixture must be playing")
    };
    let cancel = run.cancel.clone();
    let now = Instant::now();
    worker.check_output(now);
    assert_eq!(dropped.load(Ordering::Acquire), 1);
    assert!(cancel.load(Ordering::Acquire));
    assert!(!worker.state.lock().unwrap().playing);
    assert!(
        worker.state.lock().unwrap().error.is_none(),
        "recovery must not trigger client OST fallback"
    );
    assert_eq!(worker.recovery.failed_devices, ["default"]);
    worker
        .control
        .volume
        .store(0.3f32.to_bits(), Ordering::Release);
    worker.check_output(now + Duration::from_secs(1));
    assert!(worker.source.opening().is_some());
    worker.handle(rx.recv_timeout(Duration::from_secs(20)).unwrap());
    assert!(worker.output.is_some());
    let state = worker.state.lock().unwrap();
    assert!(state.playing);
    assert_eq!(state.volume.to_bits(), 0.3f32.to_bits());
    assert!(state.error.is_none());
    drop(state);
    worker.shutdown();
}

#[test]
fn failed_reopens_back_off_and_eventually_publish_a_terminal_error() {
    let (mut worker, _rx, _) = recovering_worker();
    let now = Instant::now();
    worker.check_output(now);
    for attempt in 1..=MAX_RECOVERIES {
        let retry = worker.source.take_retry().unwrap();
        assert_eq!(
            retry.at.duration_since(now),
            Duration::from_secs(attempt as u64)
        );
        worker.schedule_recovery(retry.source, retry.generation, now, "device unavailable");
    }
    assert!(worker.source.retry().is_none());
    assert!(worker.control.snapshot().0.is_none());
    assert!(
        worker
            .state
            .lock()
            .unwrap()
            .error
            .as_deref()
            .unwrap()
            .contains("recovery exhausted")
    );
    worker.check_output(now + Duration::from_secs(100));
    assert!(worker.source.opening().is_none());
}

#[test]
fn request_retired_during_backoff_is_not_restarted() {
    let (mut worker, _rx, _) = recovering_worker();
    let now = Instant::now();
    worker.check_output(now);
    // Exercise the request-side cancellation before the queued stop reaches the worker.
    worker.control.shutdown();
    worker.check_output(now + Duration::from_secs(5));
    assert!(worker.source.retry().is_none());
    assert!(worker.source.opening().is_none());
    assert!(worker.output.is_none());
}

#[test]
fn stable_output_restores_the_recovery_budget() {
    let (mut worker, _rx, _) = recovering_worker();
    worker.output = Some(
        worker
            .factory
            .open(
                &worker.settings,
                &[],
                station::AudioFormat {
                    channels: rodio::ChannelCount::new(2).unwrap(),
                    rate: rodio::SampleRate::new(44100).unwrap(),
                },
            )
            .unwrap(),
    );
    worker.recovery.recoveries = MAX_RECOVERIES;
    let now = Instant::now();
    worker.recovery.healthy_since = Some(now);
    worker.check_output(now + STABLE_OUTPUT);
    assert_eq!(worker.recovery.recoveries, 0);
}

#[test]
fn repeated_stop_during_backoff_preserves_device_cleanup_and_allows_a_fresh_play() {
    let (mut worker, rx, dropped) = recovering_worker();
    let source = worker.control.snapshot().0.unwrap();
    let now = Instant::now();
    worker.check_output(now);
    let stopped = worker.control.stop();
    worker.stop(stopped);
    worker.stop(stopped);
    worker.check_output(now + Duration::from_secs(10));
    assert_eq!(dropped.load(Ordering::Acquire), 1);
    assert!(worker.source.retry().is_none());
    assert!(worker.source.opening().is_none());
    assert_eq!(worker.recovery.recoveries, 0);
    let generation = worker.control.play(&source);
    worker.play(source, generation);
    worker.handle(rx.recv_timeout(Duration::from_secs(20)).unwrap());
    assert!(worker.state.lock().unwrap().playing);
    worker.shutdown();
    worker.shutdown();
    assert!(!worker.state.lock().unwrap().playing);
    assert!(worker.state.lock().unwrap().source.is_none());
}

#[test]
fn retired_pending_failure_cannot_clear_a_new_request_for_the_same_source() {
    let (mut worker, _rx, _) = recovering_worker();
    let (source, generation) = worker.control.snapshot();
    let source = source.unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    worker.source = SourcePhase::Opening(SourceRun {
        source: source.clone(),
        generation,
        cancel: cancel.clone(),
    });
    worker.control.stop();
    let replacement = worker.control.play(&source);
    worker.opened(
        &source,
        generation,
        &cancel,
        Err(anyhow::anyhow!("retired open failed")),
        None,
    );
    assert!(worker.control.is_current(&source, replacement));
    assert!(worker.state.lock().unwrap().error.is_none());
    assert!(worker.source.opening().is_none());
    worker.shutdown();
}

#[test]
fn repeated_shutdown_cancels_pending_work_and_rejects_its_late_device() {
    let (mut worker, _rx, dropped) = recovering_worker();
    let (source, generation) = worker.control.snapshot();
    let source = source.unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    worker.source = SourcePhase::Opening(SourceRun {
        source: source.clone(),
        generation,
        cancel: cancel.clone(),
    });
    worker.shutdown();
    worker.shutdown();
    assert!(cancel.load(Ordering::Acquire));
    let late_dropped = Arc::new(AtomicUsize::new(0));
    worker.opened(
        &source,
        generation,
        &cancel,
        Err(anyhow::anyhow!("late completion")),
        Some(Box::new(BrokenOutput(late_dropped.clone()))),
    );
    assert_eq!(late_dropped.load(Ordering::Acquire), 1);
    assert_eq!(dropped.load(Ordering::Acquire), 0);
    assert!(worker.control.snapshot().0.is_none());
    assert!(!worker.state.lock().unwrap().playing);
}

#[test]
fn source_replaced_during_backoff_discards_the_old_retry() {
    let (mut worker, _rx, _) = recovering_worker();
    let now = Instant::now();
    worker.check_output(now);
    let (source, generation) = worker.control.snapshot();
    worker
        .control
        .publish_current(
            &worker.state,
            generation,
            SourceRequirement::Exact(source.as_deref().unwrap()),
            |request, _| {
                request.source = Some("replacement".into());
            },
        )
        .unwrap();
    worker.check_output(now + Duration::from_secs(5));
    assert!(worker.source.retry().is_none());
    assert!(worker.source.opening().is_none());
    assert_eq!(worker.control.snapshot().0.as_deref(), Some("replacement"));
}

#[test]
fn reopen_failure_keeps_request_alive_until_the_retry_budget_is_exhausted() {
    let (mut worker, _rx, _) = recovering_worker();
    worker.check_output(Instant::now());
    let retry = worker.source.take_retry().unwrap();
    worker.source = SourcePhase::Opening(SourceRun {
        source: retry.source.clone(),
        generation: retry.generation,
        cancel: Arc::new(AtomicBool::new(false)),
    });
    let cancel = worker.source.opening().unwrap().cancel.clone();
    worker.opened(
        &retry.source,
        retry.generation,
        &cancel,
        Err(anyhow::anyhow!("device unavailable")),
        None,
    );
    assert!(worker.control.is_current(&retry.source, retry.generation));
    assert_eq!(worker.recovery.recoveries, 2);
    assert!(worker.source.retry().is_some());
    assert!(worker.source.opening().is_none());
}

#[test]
fn late_opener_from_before_output_failure_cannot_replace_the_recovery_opener() {
    let (mut worker, _rx, _) = recovering_worker();
    let (source, generation) = worker.control.snapshot();
    let source = source.unwrap();
    let old_cancel = Arc::new(AtomicBool::new(false));
    worker.source = SourcePhase::Opening(SourceRun {
        source: source.clone(),
        generation,
        cancel: old_cancel.clone(),
    });
    worker.check_output(Instant::now());
    assert!(old_cancel.load(Ordering::Acquire));
    let new_cancel = Arc::new(AtomicBool::new(false));
    worker.source = SourcePhase::Opening(SourceRun {
        source: source.clone(),
        generation,
        cancel: new_cancel.clone(),
    });
    let dropped = Arc::new(AtomicUsize::new(0));
    worker.opened(
        &source,
        generation,
        &old_cancel,
        Err(anyhow::anyhow!("stale completion")),
        Some(Box::new(BrokenOutput(dropped.clone()))),
    );
    assert!(Arc::ptr_eq(
        &worker.source.opening().unwrap().cancel,
        &new_cancel
    ));
    assert_eq!(dropped.load(Ordering::Acquire), 1);
    assert!(worker.output.is_none());
    assert!(worker.control.is_current(&source, generation));
}

#[test]
fn stale_stop_does_not_cancel_recovery_for_the_current_request() {
    let (mut worker, _rx, _) = recovering_worker();
    worker.check_output(Instant::now());
    let generation = worker.control.snapshot().1;
    worker.stop(generation.wrapping_sub(1));
    assert!(worker.source.retry().is_some());
    assert_eq!(worker.recovery.recoveries, 1);
}

#[test]
fn replacement_during_output_commit_cancels_candidate_without_publishing_stale_state() {
    struct ReplacingOutput {
        control: Arc<Control>,
        state: Arc<Mutex<AudioState>>,
        ring: Mutex<Option<Box<dyn rodio::Source + Send>>>,
    }
    impl AudioOutput for ReplacingOutput {
        fn set_volume(&self, _: f32) {}
        fn append(&self, source: Box<dyn rodio::Source + Send>) {
            *self.ring.lock().unwrap() = Some(source);
        }
        fn play(&self) {
            let (source, generation) = self.control.snapshot();
            // Change source identity at the output boundary without changing the
            // generation: publication must validate both, then cancel the ring.
            self.control
                .publish_current(
                    &self.state,
                    generation,
                    SourceRequirement::Exact(source.as_deref().unwrap()),
                    |request, current| {
                        request.source = Some("replacement".into());
                        current.source = Some("replacement".into());
                        current.title = Some("replacement title".into());
                        current.playing = false;
                    },
                )
                .unwrap();
        }
    }
    let (mut worker, _rx, _) = recovering_worker();
    let (source, generation) = worker.control.snapshot();
    let source = source.unwrap();
    let title = station::TitleSink::pending_for(
        Some(worker.state.clone()),
        generation,
        worker.control.clone(),
    );
    let cancel = title.cancelled.clone();
    let opened = playback::open(&source, title).unwrap();
    worker.source = SourcePhase::Opening(SourceRun {
        source: source.clone(),
        generation,
        cancel: cancel.clone(),
    });
    worker.output = Some(Box::new(ReplacingOutput {
        control: worker.control.clone(),
        state: worker.state.clone(),
        ring: Mutex::new(None),
    }));
    worker.opened(&source, generation, &cancel, Ok(opened), None);
    assert!(cancel.load(Ordering::Acquire));
    assert!(worker.source.opening().is_none());
    assert!(matches!(worker.source, SourcePhase::Idle));
    let state = worker.state.lock().unwrap();
    assert_eq!(state.source.as_deref(), Some("replacement"));
    assert_eq!(state.title.as_deref(), Some("replacement title"));
    assert!(!state.playing);
    assert!(state.error.is_none());
}

#[test]
fn output_change_retires_pending_opener_and_rejects_its_late_completion() {
    let (mut worker, rx, dropped) = recovering_worker();
    let (source, generation) = worker.control.snapshot();
    let source = source.unwrap();
    let old_cancel = Arc::new(AtomicBool::new(false));
    worker.source = SourcePhase::Opening(SourceRun {
        source: source.clone(),
        generation,
        cancel: old_cancel.clone(),
    });
    let settings = AudioOutputSettings {
        backend: crate::config::AudioBackend::Pulse,
        device: String::new(),
    };
    worker.configure(settings.clone());
    assert_eq!(dropped.load(Ordering::Acquire), 1);
    assert!(old_cancel.load(Ordering::Acquire));
    let new_cancel = worker.source.opening().unwrap().cancel.clone();
    // Reapplying an accepted snapshot must not interrupt the replacement opener.
    worker.configure(settings);
    assert!(Arc::ptr_eq(
        &new_cancel,
        &worker.source.opening().unwrap().cancel
    ));
    let stale_dropped = Arc::new(AtomicUsize::new(0));
    worker.opened(
        &source,
        generation,
        &old_cancel,
        Err(anyhow::anyhow!("old output")),
        Some(Box::new(BrokenOutput(stale_dropped.clone()))),
    );
    assert_eq!(stale_dropped.load(Ordering::Acquire), 1);
    assert!(worker.output.is_none());
    assert!(worker.state.lock().unwrap().error.is_none());
    worker.handle(rx.recv_timeout(Duration::from_secs(20)).unwrap());
    assert!(worker.state.lock().unwrap().playing);
}

#[test]
fn output_change_after_stop_does_not_restart_radio() {
    let (mut worker, rx, dropped) = recovering_worker();
    let generation = worker.control.stop();
    worker.stop(generation);
    worker.configure(AudioOutputSettings {
        backend: crate::config::AudioBackend::Pulse,
        device: String::new(),
    });
    assert_eq!(dropped.load(Ordering::Acquire), 1);
    assert!(matches!(worker.source, SourcePhase::Idle));
    assert!(worker.output.is_none());
    assert!(rx.try_recv().is_err());
    assert!(!worker.state.lock().unwrap().playing);
}

#[test]
fn failed_system_default_is_excluded_from_reopen_without_rejecting_station() {
    struct FallbackFactory;
    impl OutputFactory for FallbackFactory {
        fn open(
            &self,
            settings: &AudioOutputSettings,
            excluded: &[String],
            format: station::AudioFormat,
        ) -> anyhow::Result<Box<dyn AudioOutput>> {
            anyhow::ensure!(
                settings.backend == crate::config::AudioBackend::Default,
                "reopen lost backend preference"
            );
            anyhow::ensure!(
                excluded == ["default"],
                "reopen did not exclude failed default output"
            );
            FakeOutputFactory(Arc::new(FakeOutputState {
                opens: AtomicUsize::new(0),
                appends: AtomicUsize::new(0),
                volumes: Mutex::new(Vec::new()),
            }))
            .open(settings, excluded, format)
        }
    }
    let (mut worker, rx, _) = recovering_worker();
    worker.settings.backend = crate::config::AudioBackend::Default;
    worker.factory = Arc::new(FallbackFactory);
    let requested = worker.control.snapshot();
    let now = Instant::now();
    worker.check_output(now);
    assert!(worker.state.lock().unwrap().error.is_none());
    assert_eq!(worker.control.snapshot(), requested);
    worker.check_output(now + Duration::from_secs(1));
    worker.handle(rx.recv_timeout(Duration::from_secs(20)).unwrap());
    let state = worker.state.lock().unwrap();
    assert!(state.playing);
    assert!(state.error.is_none());
    assert_eq!(state.source, requested.0);
}

struct TrackedOutput(Arc<AtomicUsize>);
impl Drop for TrackedOutput {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::AcqRel);
    }
}
impl AudioOutput for TrackedOutput {
    fn append(&self, _: Box<dyn rodio::Source + Send>) {}
    fn set_volume(&self, _: f32) {}
    fn play(&self) {}
}

#[test]
fn matching_source_format_reuses_output_but_rate_or_channels_change_retires_it_first() {
    let mono = station::AudioFormat {
        channels: rodio::ChannelCount::new(1).unwrap(),
        rate: rodio::SampleRate::new(22050).unwrap(),
    };
    let dropped = Arc::new(AtomicUsize::new(0));
    let output = reuse_or_open_output(
        Some(Box::new(TrackedOutput(dropped.clone()))),
        Some(mono),
        mono,
        || panic!("matching format must reuse output"),
    )
    .unwrap();
    assert_eq!(dropped.load(Ordering::Acquire), 0);
    drop(output);
    for changed in [
        station::AudioFormat {
            rate: rodio::SampleRate::new(48000).unwrap(),
            ..mono
        },
        station::AudioFormat {
            channels: rodio::ChannelCount::new(2).unwrap(),
            ..mono
        },
    ] {
        let before = dropped.load(Ordering::Acquire);
        let error = reuse_or_open_output(
            Some(Box::new(TrackedOutput(dropped.clone()))),
            Some(mono),
            changed,
            || {
                assert_eq!(
                    dropped.load(Ordering::Acquire),
                    before + 1,
                    "release exclusive PCM before reopening"
                );
                anyhow::bail!("replacement unavailable")
            },
        )
        .err()
        .unwrap();
        assert!(error.to_string().contains("replacement unavailable"));
    }
}

#[test]
fn opener_passes_decoded_format_to_factory_and_discards_stale_replacement() {
    struct RecordingFactory(Arc<Mutex<Vec<station::AudioFormat>>>, Arc<AtomicUsize>);
    impl OutputFactory for RecordingFactory {
        fn open(
            &self,
            _: &AudioOutputSettings,
            _: &[String],
            format: station::AudioFormat,
        ) -> anyhow::Result<Box<dyn AudioOutput>> {
            self.0
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push(format);
            Ok(Box::new(TrackedOutput(self.1.clone())))
        }
    }
    let (mut worker, rx, _) = recovering_worker();
    let formats = Arc::new(Mutex::new(Vec::new()));
    let dropped = Arc::new(AtomicUsize::new(0));
    worker.factory = Arc::new(RecordingFactory(formats.clone(), dropped.clone()));
    let source = worker.control.snapshot().0.unwrap();
    let expected = playback::open(&source, station::TitleSink::pending(None, 0))
        .unwrap()
        .format;
    worker.control.stop();
    let generation = worker.control.play(&source);
    worker.play(source, generation);
    let completion = rx.recv_timeout(Duration::from_secs(20)).unwrap();
    assert_eq!(*formats.lock().unwrap(), [expected]);
    let stopped = worker.control.stop();
    worker.stop(stopped);
    worker.handle(completion);
    assert_eq!(dropped.load(Ordering::Acquire), 1);
    assert!(worker.output.is_none());
    assert!(!worker.state.lock().unwrap().playing);
}

fn healthy_output(worker: &mut AudioWorker) -> Arc<AtomicUsize> {
    let dropped = Arc::new(AtomicUsize::new(0));
    worker.output = Some(Box::new(TrackedOutput(dropped.clone())));
    worker.output_format = Some(station::AudioFormat {
        channels: rodio::ChannelCount::new(2).unwrap(),
        rate: rodio::SampleRate::new(44100).unwrap(),
    });
    worker.state.lock().unwrap().output_device = Some("pulse".into());
    dropped
}

#[test]
fn stopped_output_stays_warm_briefly_then_releases_the_device() {
    let (mut worker, _rx, _) = recovering_worker();
    let dropped = healthy_output(&mut worker);
    let generation = worker.control.stop();
    worker.stop(generation);
    let now = Instant::now();
    worker.check_output(now);
    worker.check_output(now + IDLE_OUTPUT.saturating_sub(Duration::from_millis(1)));
    assert_eq!(
        dropped.load(Ordering::Acquire),
        0,
        "Pause then Play reuses the warm output"
    );
    worker.check_output(now + IDLE_OUTPUT);
    assert_eq!(dropped.load(Ordering::Acquire), 1);
    assert!(worker.output.is_none());
    assert!(worker.output_format.is_none());
    assert!(worker.state.lock().unwrap().output_device.is_none());
    worker.check_output(now + IDLE_OUTPUT * 2);
    assert_eq!(dropped.load(Ordering::Acquire), 1);
}

#[test]
fn playing_output_is_never_released_as_idle() {
    let (mut worker, _rx, _) = recovering_worker();
    let dropped = healthy_output(&mut worker);
    let now = Instant::now();
    worker.check_output(now);
    worker.check_output(now + IDLE_OUTPUT * 4);
    assert_eq!(dropped.load(Ordering::Acquire), 0);
    assert!(worker.output.is_some());
}

#[test]
fn replay_within_the_grace_period_restarts_the_idle_clock() {
    let (mut worker, rx, _) = recovering_worker();
    let dropped = healthy_output(&mut worker);
    let source = worker.control.snapshot().0.unwrap();
    let stopped = worker.control.stop();
    worker.stop(stopped);
    let now = Instant::now();
    worker.check_output(now);
    let generation = worker.control.play(&source);
    worker.play(source, generation);
    worker.check_output(now + IDLE_OUTPUT);
    worker.handle(rx.recv_timeout(Duration::from_secs(20)).unwrap());
    assert!(worker.output.is_some());
    // The fake ring is dropped at once; only the stop below makes this output idle again.
    let stopped = worker.control.stop();
    worker.stop(stopped);
    worker.check_output(now + IDLE_OUTPUT * 2);
    assert!(worker.output.is_some());
    worker.check_output(now + IDLE_OUTPUT * 3);
    assert!(worker.output.is_none());
    // The silent.ogg run reused the warm output (same format) or replaced it; either way the
    // original device was released exactly once.
    assert_eq!(dropped.load(Ordering::Acquire), 1);
}

fn exhausted_worker(queued: usize) -> (AudioWorker, Receiver<WorkerMsg>, Arc<AtomicUsize>) {
    let (mut worker, rx, _) = recovering_worker();
    let dropped = healthy_output(&mut worker);
    let SourcePhase::Playing(run, _) = std::mem::take(&mut worker.source) else {
        panic!("fixture must be playing")
    };
    worker.source = SourcePhase::Playing(
        run,
        RunEnd::new(
            Arc::new(AtomicBool::new(true)),
            Arc::new(AtomicUsize::new(queued)),
        ),
    );
    (worker, rx, dropped)
}

#[test]
fn exhausted_feeder_fails_the_request_so_play_opens_again() {
    let (mut worker, rx, _) = exhausted_worker(0);
    let source = worker.control.snapshot().0.unwrap();
    let SourcePhase::Playing(run, _) = &worker.source else {
        panic!("fixture must be playing")
    };
    let cancel = run.cancel.clone();
    worker.check_output(Instant::now());
    assert!(cancel.load(Ordering::Acquire));
    assert!(matches!(worker.source, SourcePhase::Idle));
    assert!(worker.control.snapshot().0.is_none());
    {
        let state = worker.state.lock().unwrap();
        assert!(!state.playing);
        assert!(state.source.is_none());
        assert!(state.title.is_none());
        assert!(
            state
                .error
                .as_deref()
                .unwrap()
                .contains("no playable entries remain")
        );
    }
    // The same selection gets a new generation and a real reopen, not AlreadyPlaying.
    let generation = worker.control.play(&source);
    worker.play(source, generation);
    assert!(worker.source.opening().is_some());
    worker.handle(rx.recv_timeout(Duration::from_secs(20)).unwrap());
    let state = worker.state.lock().unwrap();
    assert!(state.playing);
    assert!(state.error.is_none());
}

#[test]
fn exhausted_feeder_waits_for_the_ring_to_drain() {
    let (mut worker, _rx, _) = exhausted_worker(1024);
    worker.check_output(Instant::now());
    assert!(matches!(worker.source, SourcePhase::Playing(..)));
    assert!(worker.state.lock().unwrap().playing);
    assert!(worker.state.lock().unwrap().error.is_none());
}

#[test]
fn retired_run_is_not_reported_as_exhausted() {
    let (mut worker, _rx, _) = exhausted_worker(0);
    let SourcePhase::Playing(run, _) = &worker.source else {
        panic!("fixture must be playing")
    };
    run.cancel.store(true, Ordering::Release);
    worker.check_output(Instant::now());
    assert!(matches!(worker.source, SourcePhase::Playing(..)));
    assert!(worker.state.lock().unwrap().error.is_none());
}

#[test]
fn a_panicking_opener_still_reports_opened_so_the_source_leaves_opening() {
    struct PanickingFactory;
    impl OutputFactory for PanickingFactory {
        fn open(
            &self,
            _settings: &AudioOutputSettings,
            _excluded: &[String],
            _format: station::AudioFormat,
        ) -> anyhow::Result<Box<dyn AudioOutput>> {
            std::panic::resume_unwind(Box::new("output backend fault"))
        }
    }
    let (worker, rx, _) = recovering_worker();
    let (source, generation) = worker.control.snapshot();
    let title = station::TitleSink::pending_for(
        Some(worker.state.clone()),
        generation,
        worker.control.clone(),
    );
    spawn_open_with(
        OpenRequest {
            source: source.unwrap(),
            generation,
            title,
            output: None,
            output_format: None,
            settings: AudioOutputSettings::default(),
            excluded: Vec::new(),
        },
        Arc::new(PanickingFactory),
        &worker.tx,
        |open| std::thread::Builder::new().spawn(open).map(|_| ()),
    );
    let Ok(WorkerMsg::Opened { result, output, .. }) =
        rx.recv_timeout(std::time::Duration::from_secs(20))
    else {
        panic!("the opener sent no Opened message");
    };
    assert!(output.is_none());
    let error = result.err().expect("the panic is reported as a failure");
    assert!(error.to_string().contains("failed unexpectedly"), "{error}");
}

#[test]
fn idle_worker_blocks_and_timed_work_bounds_the_wait() {
    let (mut worker, _rx, _) = recovering_worker();
    let now = Instant::now();
    assert_eq!(
        worker.next_check(now),
        Some(HEALTH_POLL),
        "a held output is polled"
    );

    // The broken output is retired into a one-second backoff: wait exactly until the retry.
    worker.check_output(now);
    assert!(worker.output.is_none());
    assert_eq!(worker.next_check(now), Some(Duration::from_secs(1)));
    assert_eq!(
        worker.next_check(now + Duration::from_secs(5)),
        Some(Duration::ZERO)
    );

    // A pending recovery budget wakes for its stable-output reset.
    worker.source = SourcePhase::Idle;
    worker.recovery.recoveries = 1;
    worker.recovery.healthy_since = Some(now);
    assert_eq!(worker.next_check(now), Some(STABLE_OUTPUT));

    // No output, no source and nothing pending: only a command can change anything.
    worker.recovery.recoveries = 0;
    assert_eq!(worker.next_check(now), None);
    worker.recovery.healthy_since = None;
    assert_eq!(worker.next_check(now), None);
}
