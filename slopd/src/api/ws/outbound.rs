//! Capability-filtered snapshots, live frame coalescing, and serialized socket writes.
//! EventMessage owns shared encoding; per-send latency stamps stay local to this socket.

use crate::application::library::Library;
use crate::application::projects::Projects;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::Message;
use futures::SinkExt;
use tokio::sync::broadcast;
use tokio::time::{Instant, sleep_until};

use super::super::App;
use super::{WatchGuard, WsSubs, WsTx};
use crate::application::{Event, EventMessage};
use crate::credentials::Cap;

/// Relationship access is read from current runtime state, never cached on a socket.
pub(super) async fn scope_live_event(
    sessions: &crate::session::SessionRuntime,
    cap: &Cap,
    ev: Arc<EventMessage>,
) -> Option<Arc<EventMessage>> {
    if !cap.is_valid() {
        return None;
    }
    if cap.may_create() {
        return Some(ev);
    }
    match ev.event() {
        Event::Sessions { sessions: views } => {
            let mut filtered: Option<Vec<_>> = None;
            for (index, view) in views.iter().enumerate() {
                if view.host || !sessions.worker_diagnostics_ok(cap, &view.name).await {
                    filtered.get_or_insert_with(|| views.iter().take(index).cloned().collect());
                } else if let Some(visible) = &mut filtered {
                    visible.push(view.clone());
                }
            }
            Some(match filtered {
                Some(sessions) => EventMessage::new(Event::Sessions { sessions }),
                None => ev,
            })
        }
        Event::Screen { screen } => sessions
            .terminal_cap_ok(cap, &screen.name, crate::credentials::Level::Ro)
            .await
            .then_some(ev),
        _ => None,
    }
}

/// Seed state that may not broadcast again until it changes, using the live event scope filter.
pub(super) async fn send_initial_snapshot(tx: &WsTx, m: &App, cap: &Cap) -> bool {
    if let Some(ev) = scope_live_event(
        &m.sessions,
        cap,
        EventMessage::new(Event::Capabilities {
            capabilities: crate::runtime::capabilities(m.services.music.output_device().is_some()),
        }),
    )
    .await
        && send(tx, cap, &ev).await.is_err()
    {
        return false;
    }
    if let Some(ev) = scope_live_event(
        &m.sessions,
        cap,
        EventMessage::new(Event::Sessions {
            sessions: m.sessions.views().await,
        }),
    )
    .await
        && send(tx, cap, &ev).await.is_err()
    {
        return false;
    }
    if !cap.may_create() {
        return true;
    }
    // Query each root-only source only after the preceding send succeeds.
    let ev = EventMessage::new(Event::Usage {
        usage: m.services.usage().await,
    });
    if send(tx, cap, &ev).await.is_err() {
        return false;
    }
    let ev = EventMessage::new(Event::Projects {
        projects: Projects::new(m).projects().await,
    });
    if send(tx, cap, &ev).await.is_err() {
        return false;
    }
    let ev = EventMessage::new(Event::Library {
        library: Library::new(m).library().await,
    });
    if send(tx, cap, &ev).await.is_err() {
        return false;
    }
    // Restore the selected station before publishing its playback state. Catalog
    // reconciliation invalidates client metadata, even for an unchanged stream.
    let ev = EventMessage::new(Event::Jukebox {
        jukebox: crate::jukebox::catalog(),
    });
    if send(tx, cap, &ev).await.is_err() {
        return false;
    }
    let ev = EventMessage::new(Event::Audio {
        audio: m.services.music.state().await,
    });
    send(tx, cap, &ev).await.is_ok()
}

/// Longest wait for one socket write before the peer counts as stalled.
const SEND_DEADLINE: Duration = Duration::from_secs(1);

// Capture has a separate 16 ms rate limit; the shorter hold limits socket latency.
const FRAME_COALESCE: Duration = Duration::from_millis(8);

/// Latest authorized frame per pane and the last completed socket draw.
struct PendingFrames {
    frames: HashMap<String, Arc<EventMessage>>,
    last_sent: Instant,
}

impl PendingFrames {
    fn new() -> Self {
        Self {
            frames: HashMap::new(),
            last_sent: Instant::now() - FRAME_COALESCE,
        }
    }

    async fn ready(&self) {
        if self.frames.is_empty() {
            // Clean connections have no recurring timer.
            std::future::pending::<()>().await;
        } else {
            sleep_until(self.last_sent + FRAME_COALESCE).await;
        }
    }

    async fn screen(
        &mut self,
        tx: &WsTx,
        cap: &Cap,
        event: Arc<EventMessage>,
        name: String,
    ) -> Result<(), axum::Error> {
        if Instant::now().saturating_duration_since(self.last_sent) < FRAME_COALESCE {
            self.frames.insert(name, event);
        } else {
            // A held older frame must never follow this immediate send.
            self.frames.remove(&name);
            send(tx, cap, &event).await?;
            self.last_sent = Instant::now();
        }
        Ok(())
    }

    async fn flush(&mut self, tx: &WsTx, cap: &Cap) -> Result<(), axum::Error> {
        if !self.frames.is_empty() {
            for event in std::mem::take(&mut self.frames).into_values() {
                send(tx, cap, &event).await?;
            }
            self.last_sent = Instant::now();
        }
        Ok(())
    }
}

/// Coalesce live screens per pane; flush them before forwarding each control event.
pub(super) async fn run_frame_pump(
    events: broadcast::Receiver<Arc<EventMessage>>,
    tx: WsTx,
    subs: WsSubs,
    cap: Cap,
) {
    if let Err(error) = pump_frames(events, &tx, &subs, &cap).await {
        tracing::debug!("frame pump ended: {error}");
    }
}

async fn pump_frames(
    mut events: broadcast::Receiver<Arc<EventMessage>>,
    tx: &WsTx,
    subs: &WsSubs,
    cap: &Cap,
) -> Result<(), axum::Error> {
    let mut pending = PendingFrames::new();
    loop {
        tokio::select! {
            event = events.recv() => match event {
                Ok(event) => {
                    // Filter before retaining payloads in this connection's pending frames.
                    let Some(event) = scope_live_event(&tx.sessions, cap, event).await else { continue };
                    if let Event::Screen { screen } = event.event() {
                        let name = screen.name.clone();
                        if !subs.lock().await.get(&name).is_some_and(WatchGuard::is_current) {
                            continue;
                        }
                        pending.screen(tx, cap, event, name).await?;
                    } else {
                        if let Event::Clipboard { name, .. } = event.event()
                            && !subs.lock().await.get(name).is_some_and(WatchGuard::is_current)
                        {
                            continue;
                        }
                        pending.flush(tx, cap).await?;
                        send(tx, cap, &event).await?;
                    }
                }
                // Catalog events have no periodic replacement. Reconnect for a complete
                // authoritative snapshot instead of silently retaining stale control state.
                // A peer that stopped reading is the usual cause, so the close gets the
                // same deadline as every other write; the client reconnects either way.
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    let close = async { tx.lock().await.send(Message::Close(None)).await };
                    return match tokio::time::timeout(SEND_DEADLINE, close).await {
                        Ok(result) => result,
                        Err(_elapsed) => Ok(()),
                    };
                },
                Err(broadcast::error::RecvError::Closed) => return Ok(()),
            },
            () = pending.ready() => pending.flush(tx, cap).await?,
        }
    }
}

pub(super) async fn send(tx: &WsTx, cap: &Cap, ev: &Arc<EventMessage>) -> Result<(), axum::Error> {
    let mut changes = tx.authority.auth_changes();
    tokio::select! {
        biased;
        _ = super::auth_invalidated(&mut changes, cap) => {
            Err(axum::Error::new(std::io::Error::other("capability revoked")))
        }
        result = send_authorized(tx, cap, ev) => result,
    }
}

pub(super) async fn send_authorized(
    tx: &WsTx,
    cap: &Cap,
    ev: &Arc<EventMessage>,
) -> Result<(), axum::Error> {
    let _perf = crate::perf::timer("websocket-send");
    let started = crate::perf::enabled().then(std::time::Instant::now);
    // Writer contention must not retain global session admission.
    let mut writer = tx.lock().await;
    let operation = async {
        if !tx.is_valid(cap) {
            return Err(axum::Error::new(std::io::Error::other(
                "capability revoked",
            )));
        }

        let scoped;
        let ev = if cap.may_create() {
            ev
        } else {
            let Some(filtered) = scope_live_event(&tx.sessions, cap, Arc::clone(ev)).await else {
                return Ok(());
            };
            scoped = filtered;
            &scoped
        };
        let projected = match ev.event() {
            Event::Screen { screen } => tx.project_screen(screen),
            _ => None,
        };
        let bytes = ev.socket_bytes(projected).map_err(axum::Error::new)?;
        crate::perf::count(ev.event().perf_bytes_lane(), bytes.len() as u64);
        let bytes = tx.wire_bytes(bytes).map_err(axum::Error::new)?;
        // Compare with the per-event lanes to measure negotiated compression.
        crate::perf::count("websocket-bytes", bytes.len() as u64);
        // Preserve authorization through publication, but evict a stalled peer
        // before its backpressure can indefinitely prevent lifecycle or revocation.
        let result = tokio::time::timeout(SEND_DEADLINE, writer.send(Message::Binary(bytes)))
            .await
            .map_err(|_elapsed| {
                axum::Error::new(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "websocket send timed out",
                ))
            })?;
        if result.is_ok() {
            tx.segment_sent();
        }
        if let Some(started) = started {
            tracing::debug!(
                target: "slopd::perf",
                lane = "websocket-send",
                elapsed_us = crate::clock::duration_us(started.elapsed()),
                "websocket event sent"
            );
        }
        result
    };
    if cap.may_create() {
        operation.await
    } else {
        tx.sessions.session_read_operation(operation).await
    }
}
