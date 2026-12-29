//! Capability-filtered snapshots, the per-socket outbox (frame and session-list
//! coalescing, control order), and serialized socket writes.
//! EventMessage owns shared encoding; per-send latency stamps stay local to this socket.

use crate::application::library::Library;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message};
use futures::SinkExt;
use tokio::sync::broadcast;
use tokio::time::{Instant, sleep_until};

use super::super::App;
use super::{WatchGuard, WsSubs, WsTx, flow};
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
        Event::Heartbeat => Some(ev),
        Event::Sessions { sessions: views } => {
            let mut filtered: Option<Vec<_>> = None;
            for (index, view) in views.iter().enumerate() {
                if !sessions.worker_diagnostics_ok(cap, &view.name).await {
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
        // Only rows the scoped list shows; nothing at all when none of them moved.
        Event::SessionTitles { titles } => {
            let mut visible = Vec::new();
            for title in titles {
                if sessions.worker_diagnostics_ok(cap, &title.name).await {
                    visible.push(title.clone());
                }
            }
            if visible.is_empty() {
                None
            } else if visible.len() == titles.len() {
                Some(ev)
            } else {
                Some(EventMessage::new(Event::SessionTitles { titles: visible }))
            }
        }
        Event::Screen { screen } => sessions
            .terminal_cap_ok(cap, &screen.name)
            .await
            .then_some(ev),
        _ => None,
    }
}

/// Seed state that may not broadcast again until it changes, using the live event scope filter.
pub(super) async fn send_initial_snapshot(tx: &WsTx, m: &App, cap: &Cap) -> bool {
    // The scope filter drops capabilities for scoped (agent) sockets; skip building them there.
    if cap.may_create()
        && let Some(ev) = scope_live_event(
            &m.sessions,
            cap,
            EventMessage::new(Event::Capabilities {
                capabilities: crate::runtime::capabilities(
                    m.services.music.output_device().is_some(),
                )
                .await,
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
    // The catalog carries the checkouts, so the client reads nothing after connecting.
    let crate::application::projects::Catalog {
        projects,
        checkouts,
        revision,
    } = crate::application::projects::catalog(m).await;
    let ev = EventMessage::new(Event::Projects {
        projects,
        checkouts,
        revision,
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
    if send(tx, cap, &ev).await.is_err() {
        return false;
    }
    let ev = EventMessage::new(Event::Attention {
        pending: m.sessions.notifications().pending(),
    });
    send(tx, cap, &ev).await.is_ok()
}

// Tests on a stalled machine need longer to read a large message, but some wait this out.
const SEND_DEADLINE: Duration = Duration::from_secs(if cfg!(test) { 5 } else { 1 });

// Capture has a separate 16 ms rate limit; the shorter hold limits socket latency.
const FRAME_COALESCE: Duration = Duration::from_millis(8);

/// As many as the broadcast ring holds; a peer further behind reconnects for a snapshot.
pub(super) const QUEUED_CONTROL_EVENTS: usize = 256;

/// Drained from the broadcast without waiting on writes, so a slow peer cannot lag the ring.
/// Keeps the latest frame per watched pane between control events, which keep their order,
/// one session list (a newer list takes the waiting one's place) and one title delta
/// (newer titles merge into it), so neither can fill the queue of a stalled peer.
#[derive(Default)]
struct Outbox {
    queue: std::sync::Mutex<OutboxQueue>,
    ready: tokio::sync::Notify,
}

#[derive(Default)]
struct OutboxQueue {
    items: VecDeque<Queued>,
    controls: usize,
    /// Frames of the front item that already waited out the coalescing window.
    due: usize,
}

enum Queued {
    Control(Arc<EventMessage>),
    /// The latest frame per pane received since the control event before it. A newer frame
    /// takes the waiting one's place, so a busy pane cannot hold back the others when the
    /// client accepts only some frames at a time.
    Frames(VecDeque<(String, Arc<EventMessage>)>),
}

/// What the writer sends next. Frames go one by one: each may fill the client's window.
enum Outgoing {
    Control(Arc<EventMessage>),
    Frame(Arc<EventMessage>),
}

/// Why the daemon closes a live socket. Without a close frame the client reports only a code,
/// as for any network drop, so each reason reaches both the log and the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Eviction {
    /// The broadcast ring dropped this many events before the pump read them.
    Lagged(u64),
    /// More control events waited than the outbox holds.
    Backlog,
    /// One write took longer than `SEND_DEADLINE`.
    SendTimeout,
    /// No acknowledgement within `flow::ACK_DEADLINE`.
    AckStall,
    /// Nothing received within `RECEIVE_DEADLINE`.
    Silent,
}

/// Application-defined close code (RFC 6455, 4000-4999); the reason tells them apart.
const EVICTED: u16 = 4000;

impl Eviction {
    /// Shown by the client while it reconnects. A close frame holds up to 123 bytes.
    fn reason(self) -> &'static str {
        match self {
            Self::Lagged(_) => "the daemon dropped events for this client",
            Self::Backlog => "too many events waited for this client",
            Self::SendTimeout => "a message took too long to send",
            Self::AckStall => "the client stopped acknowledging messages",
            Self::Silent => "the client sent nothing for too long",
        }
    }

    fn perf_lane(self) -> &'static str {
        match self {
            Self::Lagged(_) => "websocket-closes-lagged",
            Self::Backlog => "websocket-closes-backlog",
            Self::SendTimeout => "websocket-closes-send-timeout",
            Self::AckStall => "websocket-closes-ack-stall",
            Self::Silent => "websocket-closes-silent",
        }
    }
}

/// Log the eviction and tell the client. The caller then ends the connection.
pub(super) async fn evict(tx: &WsTx, cap: &Cap, eviction: Eviction) {
    let lost = match eviction {
        Eviction::Lagged(events) => Some(events),
        _ => None,
    };
    tracing::info!(
        reason = eviction.reason(),
        lost,
        client = cap.principal().unwrap_or("user"),
        peer = tx.peer.map(tracing::field::display),
        age_s = tx.opened.elapsed().as_secs(),
        "closing a client's socket"
    );
    crate::perf::count(eviction.perf_lane(), 1);
    // The unfinished message fills the socket, and a close frame would only wait behind it.
    if eviction == Eviction::SendTimeout {
        return;
    }
    let frame = CloseFrame {
        code: EVICTED,
        reason: eviction.reason().into(),
    };
    let close = async { tx.lock().await.send(Message::Close(Some(frame))).await };
    // A peer that is already gone needs no reason.
    drop(tokio::time::timeout(SEND_DEADLINE, close).await);
}

/// A write that outlasted `SEND_DEADLINE`, unlike one the connection itself refused.
#[derive(Debug)]
struct SendTimedOut;

impl std::fmt::Display for SendTimedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("websocket send timed out")
    }
}

impl std::error::Error for SendTimedOut {}

/// How a live socket's pump ends.
#[derive(Debug)]
enum PumpEnd {
    /// The daemon is stopping.
    Closed,
    /// The connection failed or its credential ended.
    Failed(axum::Error),
    Evicted(Eviction),
}

impl From<axum::Error> for PumpEnd {
    fn from(error: axum::Error) -> Self {
        let inner = error.into_inner();
        if inner.is::<SendTimedOut>() {
            Self::Evicted(Eviction::SendTimeout)
        } else {
            Self::Failed(axum::Error::new(inner))
        }
    }
}

impl Outbox {
    fn queue(&self) -> std::sync::MutexGuard<'_, OutboxQueue> {
        // Plain queue operations cannot panic midway.
        self.queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Replace the pane's waiting frame, unless a control event queued after it.
    fn frame(&self, name: String, event: Arc<EventMessage>) {
        let mut queue = self.queue();
        if let Some(Queued::Frames(frames)) = queue.items.back_mut() {
            if let Some((_, waiting)) = frames.iter_mut().find(|(pane, _)| *pane == name) {
                *waiting = carry_input_timings(waiting, event);
            } else {
                frames.push_back((name, event));
            }
        } else {
            queue
                .items
                .push_back(Queued::Frames(VecDeque::from([(name, event)])));
        }
        drop(queue);
        self.ready.notify_one();
    }

    /// Queue a control event; false once the writer is too far behind.
    /// A session list replaces one still waiting, in its earlier place: each list is
    /// whole, and events queued after the older one (a Notification naming a new
    /// session) must still follow a list that holds it. A title delta merges into one
    /// still waiting unless a list waits after that one.
    fn control(&self, event: Arc<EventMessage>) -> bool {
        let mut queue = self.queue();
        match event.event() {
            Event::Sessions { .. } => {
                if let Some((list, waiting)) = queue.waiting(is_list) {
                    *waiting = event;
                    // Title deltas queued after the older list are older than this one,
                    // which carries every title.
                    queue.remove_after(list, is_titles);
                    return true;
                }
            }
            Event::SessionTitles { titles } => {
                let list = queue.waiting(is_list).map(|(list, _)| list);
                if let Some((index, waiting)) = queue.waiting(is_titles) {
                    if list.is_none_or(|list| list < index) {
                        *waiting = merge_titles(waiting, titles);
                        return true;
                    }
                    // A list queued after the waiting delta supersedes it; this newer
                    // delta goes after that list.
                    queue.items.remove(index);
                    queue.controls -= 1;
                }
            }
            _ => {}
        }
        if queue.controls >= QUEUED_CONTROL_EVENTS {
            return false;
        }
        queue.controls += 1;
        queue.items.push_back(Queued::Control(event));
        drop(queue);
        self.ready.notify_one();
        true
    }

    /// The next item to write. Frames wait out the coalescing window unless a control
    /// event is queued behind them, so new frames of the same panes can replace them. The
    /// window covers a batch: once its first frame goes, the others follow without another.
    async fn next(&self, last_frames: Instant) -> Outgoing {
        loop {
            let coalescing = {
                let mut queue = self.queue();
                let due = last_frames + FRAME_COALESCE;
                let lone_frames = queue.items.len() == 1
                    && matches!(queue.items.front(), Some(Queued::Frames(_)));
                if lone_frames && queue.due == 0 && Instant::now() < due {
                    Some(due)
                } else if let Some(item) = queue.pop() {
                    return item;
                } else {
                    None
                }
            };
            match coalescing {
                None => self.ready.notified().await,
                Some(deadline) => {
                    tokio::select! {
                        () = sleep_until(deadline) => {}
                        () = self.ready.notified() => {}
                    }
                }
            }
        }
    }
}

impl OutboxQueue {
    fn pop(&mut self) -> Option<Outgoing> {
        let queue = &mut *self;
        if let Some(Queued::Frames(frames)) = queue.items.front_mut() {
            if queue.due == 0 {
                queue.due = frames.len();
            }
            let frame = frames.pop_front();
            queue.due = queue.due.saturating_sub(1);
            if frames.is_empty() {
                queue.items.pop_front();
            }
            return frame.map(|(_, event)| Outgoing::Frame(event));
        }
        match queue.items.pop_front()? {
            Queued::Control(event) => {
                queue.controls -= 1;
                Some(Outgoing::Control(event))
            }
            Queued::Frames(_) => None,
        }
    }

    /// The waiting control event `matches` picks, and its position; at most one waits.
    fn waiting(&mut self, matches: fn(&Event) -> bool) -> Option<(usize, &mut Arc<EventMessage>)> {
        self.items
            .iter_mut()
            .enumerate()
            .find_map(|(index, item)| match item {
                Queued::Control(event) if matches(event.event()) => Some((index, event)),
                _ => None,
            })
    }

    fn remove_after(&mut self, index: usize, matches: fn(&Event) -> bool) {
        let mut position = 0;
        let mut removed = 0;
        self.items.retain(|item| {
            let later = position > index;
            position += 1;
            let drop = later && matches!(item, Queued::Control(event) if matches(event.event()));
            removed += usize::from(drop);
            !drop
        });
        self.controls -= removed;
    }
}

fn is_list(event: &Event) -> bool {
    matches!(event, Event::Sessions { .. })
}

fn is_titles(event: &Event) -> bool {
    matches!(event, Event::SessionTitles { .. })
}

/// One delta with the newer title of each session both name.
fn merge_titles(older: &EventMessage, newer: &[crate::session::SessionTitle]) -> Arc<EventMessage> {
    let older = match older.event() {
        Event::SessionTitles { titles } => titles.as_slice(),
        _ => &[],
    };
    let mut titles: Vec<_> = older
        .iter()
        .filter(|old| !newer.iter().any(|new| new.name == old.name))
        .cloned()
        .collect();
    titles.extend_from_slice(newer);
    EventMessage::new(Event::SessionTitles { titles })
}

/// Input traces ride on one frame only, so a replaced frame hands its traces on.
fn carry_input_timings(replaced: &EventMessage, event: Arc<EventMessage>) -> Arc<EventMessage> {
    let (Event::Screen { screen: replaced }, Event::Screen { screen }) =
        (replaced.event(), event.event())
    else {
        return event;
    };
    if replaced.input_timings.is_empty() {
        return event;
    }
    let mut screen = screen.clone();
    screen
        .input_timings
        .splice(0..0, replaced.input_timings.iter().cloned());
    EventMessage::new(Event::Screen { screen })
}

pub(super) async fn run_frame_pump(
    events: broadcast::Receiver<Arc<EventMessage>>,
    tx: WsTx,
    subs: WsSubs,
    cap: Cap,
) {
    match pump_frames(events, &tx, &subs, &cap).await {
        PumpEnd::Closed => {}
        PumpEnd::Failed(error) => tracing::debug!("frame pump ended: {error}"),
        // Catalog events have no periodic replacement: reconnect for a fresh snapshot.
        PumpEnd::Evicted(eviction) => evict(&tx, &cap, eviction).await,
    }
}

async fn pump_frames(
    events: broadcast::Receiver<Arc<EventMessage>>,
    tx: &WsTx,
    subs: &WsSubs,
    cap: &Cap,
) -> PumpEnd {
    let outbox = Outbox::default();
    tokio::select! {
        ended = receive_events(events, tx, subs, cap, &outbox) => ended,
        ended = write_events(tx, cap, &outbox) => ended,
    }
}

async fn receive_events(
    mut events: broadcast::Receiver<Arc<EventMessage>>,
    tx: &WsTx,
    subs: &WsSubs,
    cap: &Cap,
    outbox: &Outbox,
) -> PumpEnd {
    loop {
        let event = match events.recv().await {
            Ok(event) => event,
            Err(broadcast::error::RecvError::Lagged(events)) => {
                return PumpEnd::Evicted(Eviction::Lagged(events));
            }
            Err(broadcast::error::RecvError::Closed) => return PumpEnd::Closed,
        };
        // Subscriptions filter first: scoping a frame costs session lookups.
        let subscribed = match event.event() {
            Event::Screen { screen } => Some(screen.name.as_str()),
            Event::Clipboard { name, .. } => Some(name.as_str()),
            _ => None,
        };
        if let Some(name) = subscribed
            && !subs
                .lock()
                .await
                .get(name)
                .is_some_and(WatchGuard::is_current)
        {
            continue;
        }
        let Some(event) = scope_live_event(&tx.sessions, cap, event).await else {
            continue;
        };
        if let Event::Screen { screen } = event.event() {
            let name = screen.name.clone();
            outbox.frame(name, event);
        } else if !outbox.control(event) {
            return PumpEnd::Evicted(Eviction::Backlog);
        }
    }
}

async fn write_events(tx: &WsTx, cap: &Cap, outbox: &Outbox) -> PumpEnd {
    let mut last_frames = Instant::now() - FRAME_COALESCE;
    loop {
        // While the client is behind, frames keep replacing each other in the outbox
        // rather than queueing in socket buffers ahead of the next echo.
        if let Err(flow::Stalled) = tx.window.wait_open().await {
            return PumpEnd::Evicted(Eviction::AckStall);
        }
        // `next` takes an item only when it returns, so giving up on it loses nothing.
        let Ok(next) = tokio::time::timeout(super::HEARTBEAT_IDLE, outbox.next(last_frames)).await
        else {
            if let Err(error) = send(tx, cap, &EventMessage::new(Event::Heartbeat)).await {
                return error.into();
            }
            continue;
        };
        let (Outgoing::Control(event) | Outgoing::Frame(event)) = &next;
        if let Err(error) = send(tx, cap, event).await {
            return error.into();
        }
        if matches!(next, Outgoing::Frame(_)) {
            last_frames = Instant::now();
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
        let local;
        let ev = match ev.event() {
            // Only the most recently focused connection raises system notifications.
            Event::Notification { notification }
                if notification.os && !tx.sessions.notifications().delivers_os(tx.connection) =>
            {
                let mut notification = notification.clone();
                notification.os = false;
                local = EventMessage::new(Event::Notification { notification });
                &local
            }
            _ => ev,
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
        tx.window.sent(bytes.len());
        // Preserve authorization through publication, but evict a stalled peer
        // before its backpressure can indefinitely prevent lifecycle or revocation.
        let result = tokio::time::timeout(SEND_DEADLINE, writer.send(Message::Binary(bytes)))
            .await
            .map_err(|_elapsed| axum::Error::new(SendTimedOut))?;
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

#[cfg(test)]
#[path = "outbound_tests.rs"]
mod tests;
