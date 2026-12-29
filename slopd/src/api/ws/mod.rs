//! WebSocket upgrade, authentication lifetime, subscriptions, and ordered scroll replies.
//! commands owns dispatch; outbound owns snapshots, frame coalescing, and socket writes.

mod commands;
mod deltas;
mod flow;
mod outbound;
mod watch;

#[cfg(test)]
use commands::handle_client_msg;
use commands::handle_client_msg_until;
use outbound::{Eviction, evict, run_frame_pump, send, send_initial_snapshot};

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use crate::credentials::Cap;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use futures::StreamExt;
use tokio::sync::{Mutex, broadcast};
use tokio::task::JoinHandle;

use crate::application::AuthChange;
use crate::application::{Event, EventMessage};
use crate::session::{ScreenView, WatchGuard};
use crate::shared::socket_deflate::{self, MessageDeflater};

use super::types::{ClientMsg, ScrollReq};
use super::{App, err, presented_token};

/// The writer carries the credential epoch to every command and publication path.
#[derive(Clone)]
struct WsTx {
    sink: Arc<Mutex<futures::stream::SplitSink<WebSocket, Message>>>,
    /// Lock only while holding `sink`, so compression order is wire order.
    deflate: Option<Arc<std::sync::Mutex<SocketDeflate>>>,
    /// Project and commit only while holding `sink`, so baselines follow wire order.
    deltas: Arc<std::sync::Mutex<deltas::ScreenDeltas>>,
    authority: Arc<crate::application::ConfigAuthority>,
    sessions: Arc<crate::session::SessionRuntime>,
    root_generation: Option<u64>,
    /// Names this socket to the terminal size policy.
    connection: crate::session::ConnectionId,
    /// Record writes only while holding `sink`, so sizes follow wire order.
    window: Arc<flow::SendWindow>,
    opened: std::time::Instant,
    /// The network address, for the log. A reverse proxy shows its own.
    peer: Option<std::net::IpAddr>,
}

impl WsTx {
    fn new(
        sink: futures::stream::SplitSink<WebSocket, Message>,
        m: &App,
        cap: &Cap,
        root_generation: u64,
    ) -> Self {
        Self {
            sink: Arc::new(Mutex::new(sink)),
            deflate: None,
            deltas: Arc::default(),
            authority: m.config_authority.clone(),
            sessions: m.sessions.clone(),
            root_generation: cap.may_create().then_some(root_generation),
            connection: crate::session::ConnectionId::next(),
            window: Arc::default(),
            opened: std::time::Instant::now(),
            peer: None,
        }
    }

    fn with_peer(mut self, peer: Option<std::net::IpAddr>) -> Self {
        self.peer = peer;
        self
    }

    fn with_deflate(mut self) -> Self {
        self.deflate = Some(Arc::new(std::sync::Mutex::new(SocketDeflate::new())));
        self
    }

    /// Wire bytes for one message. Call only while holding the sink lock, then
    /// report a completed send with `segment_sent`.
    fn wire_bytes(&self, message: Vec<u8>) -> std::io::Result<Vec<u8>> {
        match &self.deflate {
            None => Ok(message),
            Some(deflate) => deflate
                .lock()
                .map_err(|_poisoned| std::io::Error::other("deflate stream poisoned"))?
                .compress(&message),
        }
    }

    fn segment_sent(&self) {
        if let Some(Ok(mut deflate)) = self.deflate.as_ref().map(|deflate| deflate.lock()) {
            deflate.sent();
        }
        if let Ok(mut deltas) = self.deltas.lock() {
            deltas.commit();
        }
    }

    /// Row delta for an opted-in live pane. Call only while holding the sink lock.
    fn project_screen(&self, screen: &ScreenView) -> Option<crate::shared::wire::ScreenView> {
        self.deltas.lock().ok()?.project(screen)
    }

    /// Subscriptions restart the pane's baseline; the next live frame is complete.
    fn set_row_delta(&self, name: &str, enabled: bool) {
        if let Ok(mut deltas) = self.deltas.lock() {
            if enabled {
                deltas.enable(name);
            } else {
                deltas.disable(name);
            }
        }
    }

    fn is_valid(&self, cap: &Cap) -> bool {
        cap.is_valid()
            && self
                .root_generation
                .is_none_or(|epoch| epoch == self.authority.root_generation())
    }
}

impl std::ops::Deref for WsTx {
    type Target = Mutex<futures::stream::SplitSink<WebSocket, Message>>;

    fn deref(&self) -> &Self::Target {
        &self.sink
    }
}
type WsSubs = Arc<Mutex<HashMap<String, WatchGuard>>>;

/// Liveness. The frame pump sends a `Heartbeat` once the socket has carried nothing for
/// `HEARTBEAT_IDLE`, and the client acknowledges every message it handles, so a live
/// client is never silent for much longer than that. Intake closes a socket that is: a
/// peer behind a dead network path or a frozen tab must not keep its notification
/// ownership, terminal sizes or watched panes until a write happens to fail. The
/// interval also stays under the 60 s idle timeout of common reverse proxies.
const HEARTBEAT_IDLE: std::time::Duration = std::time::Duration::from_secs(20);
const RECEIVE_DEADLINE: std::time::Duration = std::time::Duration::from_secs(50);

/// Fails closed after a compressed segment misses the sink: a cancelled sender
/// leaves a gap the peer cannot decode past; scroll replies write from their own task.
struct SocketDeflate {
    deflater: MessageDeflater,
    unsent: bool,
}

impl SocketDeflate {
    fn new() -> Self {
        Self {
            deflater: MessageDeflater::new(),
            unsent: false,
        }
    }

    fn compress(&mut self, message: &[u8]) -> std::io::Result<Vec<u8>> {
        if self.unsent {
            return Err(std::io::Error::other(
                "a compressed message was cancelled before it was sent",
            ));
        }
        let segment = self.deflater.compress(message)?;
        self.unsent = true;
        Ok(segment)
    }

    fn sent(&mut self) {
        self.unsent = false;
    }
}

/// Owns bounded scroll captures and their ordered replies for one connection.
struct ScrollReplies {
    pending: VecDeque<PendingScroll>,
}

const MAX_PENDING_SCROLLS: usize = 4;

struct PendingScroll {
    capture: JoinHandle<Option<ScreenView>>,
    ready: Option<Arc<EventMessage>>,
    /// The reply's write, once started. Intake drops `send_next` when another select branch
    /// wins; a dropped write would close a deflate socket or resend a buffered reply.
    sending: Option<JoinHandle<bool>>,
}

impl ScrollReplies {
    fn new() -> Self {
        Self {
            pending: VecDeque::new(),
        }
    }

    fn enqueue(&mut self, req: ScrollReq, m: &App, cap: &Cap, tx: &WsTx) -> bool {
        if self.pending.len() >= MAX_PENDING_SCROLLS {
            return false;
        }
        let manager = m.clone();
        let cap = cap.clone();
        let tx = tx.clone();
        let capture = tokio::spawn(async move {
            let operation = async {
                if !tx.is_valid(&cap) || !manager.sessions.terminal_cap_ok(&cap, &req.name).await {
                    return None;
                }
                manager
                    .sessions
                    .scroll_capture(&req.name, req.off, req.request_id)
                    .await
            };
            if cap.may_create() {
                let terminal = manager.sessions.terminal_input_guard(&req.name).await?;
                terminal.scope(operation).await
            } else {
                manager.sessions.session_read_operation(operation).await
            }
        });
        self.pending.push_back(PendingScroll {
            capture,
            ready: None,
            sending: None,
        });
        true
    }

    fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    async fn send_next(&mut self, tx: &WsTx, cap: &Cap) -> bool {
        let Some(pending) = self.pending.front_mut() else {
            return true;
        };
        if pending.ready.is_none() {
            match (&mut pending.capture).await {
                Ok(Some(screen)) => {
                    pending.ready = Some(EventMessage::new(Event::Screen { screen }))
                }
                Ok(None) => {
                    self.pending.pop_front();
                    return true;
                }
                Err(error) => {
                    tracing::debug!("scroll task ended: {error}");
                    self.pending.pop_front();
                    return true;
                }
            }
        }
        let sending = pending.sending.get_or_insert_with(|| {
            #[expect(
                clippy::expect_used,
                reason = "capture success installs the ready event; all other outcomes return before publication"
            )]
            let event = Arc::clone(pending.ready.as_ref().expect("capture returned a screen"));
            let (tx, cap) = (tx.clone(), cap.clone());
            tokio::spawn(async move { send(&tx, &cap, &event).await.is_ok() })
        });
        // Awaiting the handle is cancel-safe: the write itself runs to completion.
        if !matches!(sending.await, Ok(true)) {
            return false;
        }
        self.pending.pop_front();
        true
    }
}

impl Drop for ScrollReplies {
    fn drop(&mut self) {
        for pending in &self.pending {
            pending.capture.abort();
            // Teardown: the socket closes with intake, so an unfinished write has no reader.
            if let Some(sending) = &pending.sending {
                sending.abort();
            }
        }
    }
}

pub(super) async fn ws_upgrade(
    State(m): State<App>,
    auth: Option<axum::Extension<Cap>>,
    root: Option<axum::Extension<super::RootGeneration>>,
    peer: Option<ConnectInfo<std::net::SocketAddr>>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> impl IntoResponse {
    // Credentials arrive only during upgrade. Reject changes during resolution,
    // then carry the capability and generation into the connection lifetime.
    let generation_before = m.config_authority.auth_generation();
    let root_generation = m.config_authority.root_generation();
    let cap = match auth {
        Some(axum::Extension(cap)) => Some(cap),
        None => {
            m.config_authority
                .resolve_cap(presented_token(&headers).as_deref())
                .await
        }
    };
    let Some(cap) = cap.filter(Cap::is_valid) else {
        return err(
            StatusCode::UNAUTHORIZED,
            "The authentication token is missing or invalid.",
        )
        .into_response();
    };
    if !super::browser_auth::ws_origin_allowed(&headers, matches!(cap, Cap::Browser(_))) {
        return err(StatusCode::FORBIDDEN, "WebSocket origin refused").into_response();
    }
    let generation = m.config_authority.auth_generation();
    if generation != generation_before
        || root.is_some_and(|axum::Extension(accepted)| accepted.0 != root_generation)
    {
        return err(
            StatusCode::UNAUTHORIZED,
            "The caller's permissions changed during this request.",
        )
        .into_response();
    }
    let Some(protocol) = headers
        .get("sec-websocket-protocol")
        .and_then(|v| v.to_str().ok())
        .and_then(socket_deflate::select_protocol)
    else {
        return err(
            StatusCode::BAD_REQUEST,
            "Use the slopworld.protobuf.v2 WebSocket subprotocol.",
        )
        .into_response();
    };
    let peer = peer.map(|ConnectInfo(peer)| peer.ip().to_canonical());
    // Offering only the selected protocol makes the client's preference order irrelevant.
    ws.protocols([protocol])
        // A client image is at most 20 MiB, plus its Protobuf envelope. A client
        // sends one binary frame, so the frame limit must match the message limit.
        .max_frame_size(32 * 1024 * 1024)
        .max_message_size(32 * 1024 * 1024)
        .on_upgrade(move |socket| ws_run(socket, m, cap, generation, root_generation, peer))
        .into_response()
}

async fn ws_run(
    socket: WebSocket,
    m: App,
    cap: Cap,
    generation: u64,
    root_generation: u64,
    peer: Option<std::net::IpAddr>,
) {
    let compressed = socket
        .protocol()
        .is_some_and(|protocol| protocol == socket_deflate::DEFLATE_PROTOCOL);
    let (tx, rx) = socket.split();
    let mut tx = WsTx::new(tx, &m, &cap, root_generation).with_peer(peer);
    if compressed {
        tx = tx.with_deflate();
    }
    let mut auth_changes = m.config_authority.auth_changes();
    if m.config_authority.auth_generation() != generation {
        return;
    }
    // Each subscription owns a guard that keeps its reader rendering at the watched rate.
    let subs: WsSubs = Arc::new(Mutex::new(HashMap::new()));

    // Subscribe before snapshot preparation so concurrent session starts cannot be lost.
    let events = m.services.subscribe();
    let _root_viewer = cap.may_create().then(|| m.services.root_viewer());
    if !initialize_snapshot(&tx, &m, &cap, &mut auth_changes).await {
        return;
    }

    let pump = async {
        tokio::select! {
            () = browser_invalidated(&cap) => {}
            () = run_frame_pump(events, tx.clone(), subs.clone(), cap.clone()) => {}
        }
    };
    let mut intake = CommandIntake {
        tx: tx.clone(),
        rx,
        subs: subs.clone(),
        auth_changes,
        scrolls: ScrollReplies::new(),
        watcher: watch::FileWatcher::default(),
    };
    let (closed, mut closing) = tokio::sync::watch::channel(false);
    drive_connection(pump, intake.run(&m, &cap, &mut closing), closed).await;
    // Intake has settled its admitted command. Release captures, subscriptions and
    // terminal sizes, so a remaining viewer can size them.
    drop(intake);
    subs.lock().await.clear();
    m.sessions.release_terminal_sizes(tx.connection);
    m.sessions.notifications().disconnected(tx.connection);
}

/// Writer failure stops new intake, but admitted mutations retain their guards
/// through commit and cleanup. Only commands still waiting for admission are dropped.
async fn drive_connection(
    pump: impl std::future::Future<Output = ()>,
    intake: impl std::future::Future<Output = ()>,
    closed: tokio::sync::watch::Sender<bool>,
) {
    tokio::pin!(intake);
    tokio::select! {
        () = pump => {
            closed.send_replace(true);
            intake.await;
        }
        () = &mut intake => {}
    }
}

async fn connection_closed(closing: &mut tokio::sync::watch::Receiver<bool>) {
    drop(closing.wait_for(|closed| *closed).await);
}

async fn browser_invalidated(cap: &Cap) {
    match cap {
        Cap::Browser(lease) => lease.invalidated().await,
        _ => std::future::pending().await,
    }
}

/// Initialization has no committed effects, so revocation can cancel stalled reads/writes.
async fn initialize_snapshot(
    tx: &WsTx,
    m: &App,
    cap: &Cap,
    changes: &mut broadcast::Receiver<AuthChange>,
) -> bool {
    tokio::select! {
        biased;
        () = browser_invalidated(cap) => false,
        _ = auth_invalidated(changes, cap) => false,
        sent = send_initial_snapshot(tx, m, cap) => sent,
    }
}

/// Socket intake remains independent of history capture completion. Replies keep
/// their own FIFO; subscriptions and input retain their wire arrival order.
struct CommandIntake {
    tx: WsTx,
    rx: futures::stream::SplitStream<WebSocket>,
    subs: WsSubs,
    auth_changes: broadcast::Receiver<AuthChange>,
    scrolls: ScrollReplies,
    watcher: watch::FileWatcher,
}

impl CommandIntake {
    async fn run(&mut self, m: &App, cap: &Cap, closing: &mut tokio::sync::watch::Receiver<bool>) {
        let mut watch_changes = m.sessions.watch_changes();
        // Include removals that happened before this receiver was installed.
        self.retire_watches().await;
        let mut silent_until = tokio::time::Instant::now() + RECEIVE_DEADLINE;
        loop {
            tokio::select! {
                biased;
                () = connection_closed(closing) => break,
                invalidated = auth_invalidated(&mut self.auth_changes, cap) => {
                    if invalidated { break; }
                }
                changed = watch_changes.changed() => {
                    if changed.is_err() { break; }
                    self.retire_watches().await;
                }
                sent = self.scrolls.send_next(&self.tx, cap), if self.scrolls.has_pending() => {
                    if !sent { break; }
                }
                msg = self.rx.next() => {
                    let Some(Ok(msg)) = msg else { break };
                    silent_until = tokio::time::Instant::now() + RECEIVE_DEADLINE;
                    if matches!(msg, Message::Close(_)) { break; }
                    let Message::Binary(bytes) = msg else { continue };
                    let Ok(cm) = super::client_message::decode(&bytes) else {
                        tracing::debug!("invalid Protobuf command");
                        continue;
                    };

                    if let ClientMsg::Scroll(req) = cm {
                        // Drop the request unanswered; closing would cost every pane its socket.
                        if !self.scrolls.enqueue(req, m, cap, &self.tx) {
                            tracing::debug!("dropping a scroll request over the queue limit");
                        }
                        continue;
                    }
                    if let ClientMsg::Watch { directories, files, checkouts } = cm {
                        let request = watch::WatchRequest { directories, files, checkouts };
                        self.watcher.request(request, cap, &self.tx);
                        continue;
                    }
                    // History replies carry their session and request identity. Keep
                    // their FIFO order, but never put panel switches or input behind them.
                    if !Box::pin(handle_client_msg_until(cm, m, cap, &self.tx, &self.subs, connection_closed(closing))).await { break; }
                    // Time spent in a command is not the peer's silence: its frames wait in `rx`.
                    silent_until = tokio::time::Instant::now() + RECEIVE_DEADLINE;
                }
                // Last, so frames that queued while another arm ran count before the deadline.
                () = tokio::time::sleep_until(silent_until) => {
                    evict(&self.tx, cap, Eviction::Silent).await;
                    break;
                }
            }
        }
    }
}

impl CommandIntake {
    /// Drop subscriptions and delta baselines of deleted or renamed sessions.
    async fn retire_watches(&self) {
        self.subs.lock().await.retain(|name, guard| {
            let current = guard.is_current();
            if !current {
                self.tx.set_row_delta(name, false);
            }
            current
        });
    }
}

async fn auth_invalidated(changes: &mut broadcast::Receiver<AuthChange>, cap: &Cap) -> bool {
    loop {
        match changes.recv().await {
            Ok(AuthChange::CredentialsRevoked) => {
                if !cap.is_valid() {
                    return true;
                }
            }
            Ok(AuthChange::RootTokenChanged) => {
                if cap.may_create() {
                    return true;
                }
            }
            Err(_) => return true,
        }
    }
}

#[cfg(test)]
mod tests;
