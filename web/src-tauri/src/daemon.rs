//! Daemon bridge for the webview.
//!
//! Owns the endpoint descriptor, the credential, HTTP forwarding and daemon sockets.
//! The webview sends and receives opaque Protobuf bytes; it never sees the token.
//! Each request reads the descriptor afresh, so a failed read never reuses old
//! credentials. The socket offers the deflate subprotocol and hands the webview
//! complete, inflated `Event` payloads in wire order.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tauri::ipc::{Channel, InvokeBody, InvokeResponseBody, Request, Response};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::{self, client::IntoClientRequest, http::HeaderValue};
use url::Url;

#[expect(dead_code, reason = "the shell only needs the endpoint path")]
#[path = "../../../slopd/src/shared/application_paths.rs"]
mod application_paths;
#[expect(dead_code, reason = "the shell only inflates; the daemon deflates")]
#[path = "../../../slopd/src/shared/socket_deflate.rs"]
mod socket_deflate;
use socket_deflate::{DEFLATE_PROTOCOL, MessageInflater, PROTOCOL};

const PROTOBUF: &str = "application/x-protobuf";
const MAX_MESSAGE: usize = 32 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
// tungstenite 0.24 rejects offer lists that contain spaces.
const OFFER: &str = "slopworld.protobuf.v2.deflate,slopworld.protobuf.v2";

// ---- endpoint ----------------------------------------------------------------

#[derive(Clone, PartialEq, Eq)]
struct Endpoint {
    /// Directory base: relative routes keep the daemon's mount path.
    base: Url,
    token: HeaderValue,
}

#[derive(Deserialize)]
struct Descriptor {
    url: String,
    token: String,
}

/// `SLOPWORLD_ENDPOINT` picks a daemon for the client alone; otherwise the descriptor is
/// where slopctl finds it.
fn descriptor_path(lookup: impl Fn(&'static str) -> Option<OsString>) -> PathBuf {
    match lookup("SLOPWORLD_ENDPOINT") {
        Some(path) => application_paths::expand_home(PathBuf::from(path), lookup),
        None => application_paths::Mode::Native.endpoint_path_with(lookup),
    }
}

async fn endpoint() -> Result<Endpoint> {
    let path = descriptor_path(std::env::var_os);
    let text = tokio::fs::read_to_string(&path)
        .await
        .with_context(|| format!("read endpoint descriptor {}", path.display()))?;
    // A TOML error's Display quotes the offending line, which may be the token line, and
    // this error reaches the webview: keep the position only.
    let descriptor: Descriptor = toml::from_str(&text).map_err(|error| {
        let line = error
            .span()
            .and_then(|span| text.get(..span.start))
            .map(|before| before.matches('\n').count() + 1);
        match line {
            Some(line) => anyhow!("parse endpoint descriptor: invalid TOML at line {line}"),
            None => anyhow!("parse endpoint descriptor: invalid TOML"),
        }
    })?;
    let mut base = Url::parse(&descriptor.url).context("invalid daemon URL")?;
    if !matches!(base.scheme(), "http" | "https")
        || base.host_str().is_none()
        || !base.username().is_empty()
        || base.password().is_some()
        || base.query().is_some()
        || base.fragment().is_some()
    {
        bail!("expected an HTTP or HTTPS daemon URL without credentials, query, or fragment");
    }
    base.set_path(&format!("{}/", base.path().trim_end_matches('/')));
    let token = HeaderValue::from_str(descriptor.token.trim()).context("invalid daemon token")?;
    Ok(Endpoint { base, token })
}

/// Only daemon API routes. Segments are checked and the query kept as encoded; URL
/// parsing resolves encoded dot segments, so the joined URL must stay under `api/`.
fn api_route(base: &Url, path: &str) -> Result<Url> {
    let relative = path.strip_prefix('/').unwrap_or(path);
    let route = relative
        .split_once('?')
        .map_or(relative, |(route, _query)| route);
    let dot_segment = |segment: &str| {
        let decoded = segment.to_ascii_lowercase().replace("%2e", ".");
        decoded == "." || decoded == ".."
    };
    if !route.starts_with("api/")
        || route.contains('\\')
        || route.contains("://")
        || relative.contains('#')
        || route.split('/').any(dot_segment)
    {
        bail!("not a daemon API route: {path}");
    }
    let url = base.join(relative)?;
    let mount = base.join("api/")?;
    if url.origin() != base.origin() || !url.path().starts_with(mount.path()) {
        bail!("not a daemon API route: {path}");
    }
    Ok(url)
}

// ---- shared state ------------------------------------------------------------

pub struct Bridge {
    http: reqwest::Client,
    sockets: Arc<Mutex<HashMap<u64, SocketRoute>>>,
    endpoint_identity: Mutex<Option<(Endpoint, u64)>>,
    next_socket: AtomicU64,
    requests: Requests,
}

/// Cancellable requests by webview ID. An early cancel leaves a mark that expires after
/// `CANCEL_MARK_TTL`; pages start IDs at random so reloads avoid marked IDs.
#[derive(Default)]
struct Requests(Mutex<HashMap<u64, Cancel>>);

enum Cancel {
    Running(oneshot::Sender<()>),
    Cancelled(Instant),
}

/// How long a cancel that found no running request is remembered. A cancel only races
/// ahead of its own request's start, so this needs to outlast IPC delay, not the request.
const CANCEL_MARK_TTL: Duration = Duration::from_secs(60);

struct Registered<'a> {
    requests: &'a Requests,
    id: u64,
}

impl Drop for Registered<'_> {
    fn drop(&mut self) {
        locked(&self.requests.0).remove(&self.id);
    }
}

impl Requests {
    /// `None` when the request was cancelled before it started.
    fn register(&self, id: u64) -> Option<(Registered<'_>, oneshot::Receiver<()>)> {
        self.register_at(id, Instant::now())
    }

    fn register_at(
        &self,
        id: u64,
        now: Instant,
    ) -> Option<(Registered<'_>, oneshot::Receiver<()>)> {
        let mut requests = locked(&self.0);
        expire_marks(&mut requests, now);
        if matches!(requests.remove(&id), Some(Cancel::Cancelled(_))) {
            return None;
        }
        let (cancel, cancelled) = oneshot::channel();
        requests.insert(id, Cancel::Running(cancel));
        Some((Registered { requests: self, id }, cancelled))
    }

    fn cancel(&self, id: u64) {
        self.cancel_at(id, Instant::now());
    }

    fn cancel_at(&self, id: u64, now: Instant) {
        let mut requests = locked(&self.0);
        expire_marks(&mut requests, now);
        match requests.remove(&id) {
            Some(Cancel::Running(cancel)) => drop(cancel.send(())),
            _ => {
                requests.insert(id, Cancel::Cancelled(now));
            }
        }
    }
}

fn expire_marks(requests: &mut HashMap<u64, Cancel>, now: Instant) {
    requests.retain(|_, entry| match entry {
        Cancel::Running(_) => true,
        Cancel::Cancelled(at) => now.saturating_duration_since(*at) < CANCEL_MARK_TTL,
    });
}

struct SocketRoute {
    endpoint: Endpoint,
    outbound: mpsc::UnboundedSender<Outbound>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SocketConnect {
    id: u64,
    endpoint_identity: u64,
}

enum Outbound {
    Message(Vec<u8>),
    Close,
}

impl Bridge {
    pub fn new() -> Result<Self> {
        Ok(Self {
            http: http_client()?,
            sockets: Arc::default(),
            endpoint_identity: Mutex::default(),
            next_socket: AtomicU64::new(1),
            requests: Requests::default(),
        })
    }
}

/// No proxies or redirects: credentials stay at the selected endpoint.
///
/// Only connecting is bounded. Routes such as song recognition, commits with hooks and
/// worktree or worker creation legitimately run past any fixed total, and giving up
/// cancels the daemon's work. The webview's `AbortSignal` owns cancellation, through
/// `daemon_http_cancel`, as it does for `fetch` in the browser transport.
fn http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .build()
        .context("build the HTTP client")
}

/// Bridge tables hold plain routes, so they stay valid after a panicking holder.
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn header<'a>(request: &'a Request<'_>, name: &str) -> Result<&'a str, String> {
    request
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| format!("missing {name}"))
}

fn raw_body(request: &Request<'_>) -> Vec<u8> {
    match request.body() {
        InvokeBody::Raw(bytes) => bytes.clone(),
        InvokeBody::Json(_) => Vec::new(),
    }
}

// ---- HTTP --------------------------------------------------------------------

#[derive(Serialize)]
pub struct HttpFailure {
    status: u16,
    message: String,
    body: Vec<u8>,
}

impl HttpFailure {
    #[expect(clippy::needless_pass_by_value, reason = "passed directly to map_err")]
    fn local(message: impl ToString) -> Self {
        Self {
            status: 0,
            message: message.to_string(),
            body: Vec::new(),
        }
    }
}

/// Forward one Protobuf request; with `x-request`, `daemon_http_cancel` can drop it.
#[tauri::command]
pub async fn daemon_http(
    request: Request<'_>,
    bridge: tauri::State<'_, Bridge>,
) -> Result<Response, HttpFailure> {
    let cancellable = match header(&request, "x-request") {
        Ok(id) => Some(
            id.parse::<u64>()
                .map_err(|error| HttpFailure::local(format!("bad request id: {error}")))?,
        ),
        Err(_missing) => None,
    };
    let Some(id) = cancellable else {
        return forward(&request, &bridge).await;
    };
    let Some((_registered, cancelled)) = bridge.requests.register(id) else {
        return Err(HttpFailure::local("request cancelled"));
    };
    tokio::select! {
        reply = forward(&request, &bridge) => reply,
        _ = cancelled => Err(HttpFailure::local("request cancelled")),
    }
}

/// Cancel a request started with this `x-request` ID; unknown IDs are remembered.
#[tauri::command]
#[expect(
    clippy::needless_pass_by_value,
    reason = "Tauri commands take their arguments by value"
)]
pub fn daemon_http_cancel(id: u64, bridge: tauri::State<'_, Bridge>) {
    bridge.requests.cancel(id);
}

async fn forward(request: &Request<'_>, bridge: &Bridge) -> Result<Response, HttpFailure> {
    let method = header(request, "x-method").map_err(HttpFailure::local)?;
    let method = match method {
        "GET" | "POST" | "PUT" | "DELETE" | "PATCH" => {
            reqwest::Method::from_bytes(method.as_bytes()).map_err(HttpFailure::local)?
        }
        other => return Err(HttpFailure::local(format!("unsupported method {other}"))),
    };
    let path = header(request, "x-path")
        .map_err(HttpFailure::local)?
        .to_owned();
    let body = raw_body(request);
    let id = header(request, "x-socket")
        .and_then(|id| {
            id.parse::<u64>()
                .map_err(|error| format!("bad socket id: {error}"))
        })
        .map_err(HttpFailure::local)?;
    let (accepted, outbound) = {
        let sockets = locked(&bridge.sockets);
        let route = sockets
            .get(&id)
            .ok_or_else(|| HttpFailure::local("socket closed"))?;
        (route.endpoint.clone(), route.outbound.clone())
    };

    let current = endpoint().await;
    if current.as_ref().ok() != Some(&accepted) {
        drop(outbound.send(Outbound::Close));
        return Err(HttpFailure::local("Daemon endpoint changed. Reconnecting."));
    }
    let endpoint = accepted;
    let url = api_route(&endpoint.base, &path).map_err(|e| HttpFailure::local(format!("{e:#}")))?;
    let mut outgoing = bridge
        .http
        .request(method.clone(), url)
        .header("x-slop-token", endpoint.token)
        .header(reqwest::header::CONTENT_TYPE, PROTOBUF);
    // The daemon decides whether this credential may use the named task identity.
    if let Some(caller) = request.headers().get("x-slop-session") {
        outgoing = outgoing.header("x-slop-session", caller);
    }
    if method != reqwest::Method::GET {
        outgoing = outgoing.body(body);
    }
    let reply = outgoing
        .send()
        .await
        .map_err(|e| HttpFailure::local(format!("{path}: {e}")))?;
    let status = reply.status();
    let bytes = reply
        .bytes()
        .await
        .map_err(|e| HttpFailure::local(format!("{path}: {e}")))?
        .to_vec();
    if !status.is_success() {
        return Err(HttpFailure {
            status: status.as_u16(),
            message: format!("{method} {path}: HTTP {}", status.as_u16()),
            body: bytes,
        });
    }
    Ok(Response::new(bytes))
}

// ---- socket ------------------------------------------------------------------

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SocketStatus {
    Closed { reason: String },
}

/// Open a daemon socket. Resolves once connected; events then stream over `messages`
/// and exactly one `Closed` arrives over `status`.
#[tauri::command]
pub async fn daemon_connect(
    messages: Channel<InvokeResponseBody>,
    status: Channel<SocketStatus>,
    bridge: tauri::State<'_, Bridge>,
) -> Result<SocketConnect, String> {
    let endpoint = endpoint().await.map_err(|e| format!("{e:#}"))?;
    let mut target = endpoint.base.join("ws").map_err(|e| e.to_string())?;
    let scheme = if target.scheme() == "https" {
        "wss"
    } else {
        "ws"
    };
    target
        .set_scheme(scheme)
        .map_err(|()| "invalid socket scheme".to_owned())?;
    let mut upstream = target
        .as_str()
        .into_client_request()
        .map_err(|e| e.to_string())?;
    upstream
        .headers_mut()
        .insert("x-slop-token", endpoint.token.clone());
    upstream
        .headers_mut()
        .insert("sec-websocket-protocol", HeaderValue::from_static(OFFER));

    let limits = tungstenite::protocol::WebSocketConfig {
        max_message_size: Some(MAX_MESSAGE),
        max_frame_size: Some(MAX_MESSAGE),
        ..Default::default()
    };
    let (socket, response) = tokio::time::timeout(
        CONNECT_TIMEOUT,
        tokio_tungstenite::connect_async_with_config(upstream, Some(limits), false),
    )
    .await
    .map_err(|_elapsed| "daemon socket timed out".to_owned())?
    .map_err(|e| format!("daemon socket: {e}"))?;

    let selected = response
        .headers()
        .get("sec-websocket-protocol")
        .and_then(|v| v.to_str().ok());
    let inflater = match selected {
        Some(PROTOCOL) => None,
        Some(DEFLATE_PROTOCOL) => Some(MessageInflater::new(MAX_MESSAGE)),
        other => return Err(format!("daemon selected unexpected protocol {other:?}")),
    };

    // Commit: register the outbound queue, then start the pumps.
    let id = bridge.next_socket.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::unbounded_channel();
    let endpoint_identity = {
        let mut identity = locked(&bridge.endpoint_identity);
        match identity.as_ref() {
            Some((previous, identity)) if previous == &endpoint => *identity,
            _ => {
                *identity = Some((endpoint.clone(), id));
                id
            }
        }
    };
    locked(&bridge.sockets).insert(
        id,
        SocketRoute {
            endpoint,
            outbound: tx,
        },
    );
    let sockets = Arc::clone(&bridge.sockets);
    tauri::async_runtime::spawn(async move {
        let reason = pump(socket, inflater, rx, &messages).await;
        locked(&sockets).remove(&id);
        drop(status.send(SocketStatus::Closed { reason }));
    });
    Ok(SocketConnect {
        id,
        endpoint_identity,
    })
}

type Upstream =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Full-duplex relay until either side ends. Returns the close reason.
async fn pump(
    socket: Upstream,
    mut inflater: Option<MessageInflater>,
    mut outbound: mpsc::UnboundedReceiver<Outbound>,
    messages: &Channel<InvokeResponseBody>,
) -> String {
    let (mut sink, mut stream) = socket.split();
    loop {
        tokio::select! {
            incoming = stream.next() => match incoming {
                Some(Ok(tungstenite::Message::Binary(segment))) => {
                    let payload = match inflater.as_mut() {
                        Some(inflater) => match inflater.inflate(&segment) {
                            Ok(payload) => payload,
                            // The streams have diverged; only a new socket recovers.
                            Err(error) => return format!("inflate failed: {error}"),
                        },
                        None => segment,
                    };
                    if messages.send(InvokeResponseBody::Raw(payload)).is_err() {
                        return "webview channel closed".to_owned();
                    }
                }
                Some(Ok(tungstenite::Message::Close(frame))) => {
                    return frame.map_or_else(|| "daemon closed the socket".to_owned(), |f| f.reason.into_owned());
                }
                Some(Ok(_)) => {}
                Some(Err(error)) => return format!("daemon socket: {error}"),
                None => return "daemon socket ended".to_owned(),
            },
            command = outbound.recv() => match command {
                Some(Outbound::Message(bytes)) => {
                    if let Err(error) = sink.send(tungstenite::Message::Binary(bytes)).await {
                        return format!("daemon socket: {error}");
                    }
                }
                Some(Outbound::Close) | None => {
                    drop(sink.send(tungstenite::Message::Close(None)).await);
                    return "closed by client".to_owned();
                }
            },
        }
    }
}

/// Queue one client message. Order is preserved per socket.
#[tauri::command]
#[expect(
    clippy::needless_pass_by_value,
    reason = "Tauri commands take their arguments by value"
)]
pub fn daemon_send(request: Request<'_>, bridge: tauri::State<'_, Bridge>) -> Result<(), String> {
    let id: u64 = header(&request, "x-socket")?
        .parse()
        .map_err(|error| format!("bad socket id: {error}"))?;
    let sockets = locked(&bridge.sockets);
    let route = sockets.get(&id).ok_or("socket closed")?;
    route
        .outbound
        .send(Outbound::Message(raw_body(&request)))
        .map_err(|_unsent| "socket closed".to_owned())
}

#[tauri::command]
#[expect(
    clippy::needless_pass_by_value,
    reason = "Tauri commands take their arguments by value"
)]
pub fn daemon_close(id: u64, bridge: tauri::State<'_, Bridge>) {
    if let Some(route) = locked(&bridge.sockets).get(&id) {
        drop(route.outbound.send(Outbound::Close));
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    #[test]
    fn the_client_variable_overrides_the_descriptor_slopctl_uses() {
        let path = |set: &[(&str, &str)]| {
            descriptor_path(|key| {
                set.iter()
                    .find(|(name, _)| *name == key)
                    .map(|(_, value)| OsString::from(value))
            })
        };
        let home = ("HOME", "/home/test");
        for (set, expected) in [
            (
                vec![home],
                "/home/test/.config/slopworld/endpoints/local.toml",
            ),
            // An empty or relative XDG directory must not select a file in the working directory.
            (
                vec![home, ("XDG_CONFIG_HOME", "")],
                "/home/test/.config/slopworld/endpoints/local.toml",
            ),
            (
                vec![home, ("SLOPD_CONFIG_ROOT", "~/cfg")],
                "/home/test/cfg/endpoints/local.toml",
            ),
            (vec![home, ("SLOPD_ENDPOINT", "/moved.toml")], "/moved.toml"),
            (
                vec![
                    home,
                    ("SLOPD_ENDPOINT", "/moved.toml"),
                    ("SLOPWORLD_ENDPOINT", "~/other.toml"),
                ],
                "/home/test/other.toml",
            ),
        ] {
            assert_eq!(path(&set), PathBuf::from(expected), "{set:?}");
        }
    }

    /// The paused clock jumps straight to the daemon's late reply, so any total timeout
    /// shorter than it would fire first.
    #[tokio::test(start_paused = true)]
    async fn the_bridge_waits_for_a_slow_daemon_reply() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let daemon = tokio::spawn(async move {
            let (mut stream, _peer) = listener.accept().await.unwrap();
            let mut request = [0; 4096];
            let read = stream.read(&mut request).await.unwrap();
            assert!(read > 0, "the request arrived");
            tokio::time::sleep(Duration::from_secs(120)).await;
            stream
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok")
                .await
                .unwrap();
        });
        let reply = http_client()
            .unwrap()
            .post(format!("http://{address}/api/jukebox/recognize"))
            .send()
            .await
            .expect("no total timeout cuts the request");
        assert_eq!(reply.text().await.unwrap(), "ok");
        daemon.await.unwrap();
    }

    #[test]
    fn api_routes_stay_under_the_daemon_mount() {
        let base = Url::parse("http://127.0.0.1:7717/prefix/").unwrap();
        assert_eq!(
            api_route(&base, "/api/sessions").unwrap().as_str(),
            "http://127.0.0.1:7717/prefix/api/sessions"
        );
        api_route(&base, "/ws").unwrap_err();
        api_route(&base, "/api/../secret").unwrap_err();
        api_route(&base, "http://evil/api/x").unwrap_err();
        for path in [
            "/api/%2e%2e/secret",
            "/api/.%2E/secret",
            "/api/%2e./secret",
            "/api/%2e%2e/%2e%2e/x",
            "/api/x/%2E%2E/%2e%2e/y",
            "/api/./x",
            "/api\\..\\x",
            "/api/x#y",
        ] {
            api_route(&base, path).unwrap_err();
        }
    }

    #[test]
    fn api_route_queries_keep_dots_as_text() {
        let base = Url::parse("http://127.0.0.1:7717/prefix/").unwrap();
        assert_eq!(
            api_route(&base, "/api/search?q=a..b").unwrap().as_str(),
            "http://127.0.0.1:7717/prefix/api/search?q=a..b"
        );
        assert_eq!(
            api_route(&base, "/api/files/read?path=release..draft.txt")
                .unwrap()
                .as_str(),
            "http://127.0.0.1:7717/prefix/api/files/read?path=release..draft.txt"
        );
        assert_eq!(
            api_route(&base, "/api/files/read?path=..%2Fsecret")
                .unwrap()
                .path(),
            "/prefix/api/files/read"
        );
        api_route(&base, "/api/files/a..b").unwrap();
    }

    #[test]
    fn a_cancel_reaches_its_request_even_before_it_starts() {
        let requests = Requests::default();
        let (registered, mut cancelled) = requests.register(1).unwrap();
        requests.cancel(1);
        cancelled.try_recv().unwrap();
        drop(registered);
        assert!(locked(&requests.0).is_empty());

        requests.cancel(2);
        assert!(requests.register(2).is_none());
        let (registered, _cancelled) = requests.register(2).unwrap();
        drop(registered);
        assert!(locked(&requests.0).is_empty());
    }

    #[test]
    fn a_cancel_that_arrives_after_its_request_finished_expires() {
        let requests = Requests::default();
        let start = Instant::now();
        let (registered, _cancelled) = requests.register_at(1, start).unwrap();
        drop(registered);
        requests.cancel_at(1, start);
        assert!(
            requests.register_at(1, start).is_none(),
            "an early cancel still applies"
        );
        requests.cancel_at(1, start);
        let later = start + CANCEL_MARK_TTL;
        let (registered, _cancelled) = requests
            .register_at(1, later)
            .expect("the late mark expired");
        drop(registered);
        requests.cancel_at(2, start);
        requests.cancel_at(3, later);
        assert_eq!(locked(&requests.0).keys().copied().collect::<Vec<_>>(), [3]);
    }
}
