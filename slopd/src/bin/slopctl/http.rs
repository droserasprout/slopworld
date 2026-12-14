//! CLI endpoint credentials, bounded Protobuf transport, and connection status projection.
//! Failures carry a class so `task wait` can retry transient ones.
use crate::commands::{TaskDirection, task_list_path};
use crate::shared::{http_wire, wire};
use prost::Message;
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

const TOKEN_HEADER: &str = crate::shared::protocol::TOKEN_HEADER;
const SESSION_HEADER: &str = crate::shared::protocol::SESSION_HEADER;

#[derive(Clone, Deserialize)]
pub(crate) struct Endpoint {
    pub(crate) url: String,
    pub(crate) token: String,
    #[serde(skip)]
    pub(crate) source: Option<PathBuf>,
}

impl Endpoint {
    /// `None` for environment endpoints.
    pub(crate) fn reload(&self) -> Option<Result<Self, String>> {
        self.source.as_deref().map(read_descriptor)
    }
}

/// Without timeouts a half-open connection blocks forever.
#[derive(Clone, Copy)]
pub(crate) struct Timeouts {
    pub(crate) connect: Duration,
    pub(crate) read: Duration,
    pub(crate) write: Duration,
}

pub(crate) const TIMEOUTS: Timeouts = Timeouts {
    connect: Duration::from_secs(10),
    read: Duration::from_secs(60),
    write: Duration::from_secs(600),
};

/// Health probes must settle inside the container healthcheck's three-second timeout.
pub(crate) const HEALTH_TIMEOUTS: Timeouts = Timeouts {
    connect: Duration::from_secs(1),
    read: Duration::from_secs(2),
    write: Duration::from_secs(1),
};

/// What `status` asks the daemon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StatusScope {
    /// Health, then the caller's pending task counts.
    Full,
    /// Health alone, under `HEALTH_TIMEOUTS`: does the daemon answer?
    Health,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FailureKind {
    /// No usable reply: connection errors, timeouts, gateway pages, and daemon 5xx.
    Unavailable,
    Unauthorized,
    Refused(u16),
    Invalid,
}

#[derive(Debug)]
pub(crate) struct RequestError {
    pub(crate) kind: FailureKind,
    pub(crate) message: String,
    /// A Protobuf reply or a passing 5xx/408/429 shows a daemon or its gateway; other pages
    /// (SPA fallback, captive portal) do not, so a wrong URL fails fast.
    pub(crate) answered: bool,
}

impl RequestError {
    fn new(kind: FailureKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            answered: false,
        }
    }

    fn answered(kind: FailureKind, message: impl Into<String>) -> Self {
        Self {
            answered: true,
            ..Self::new(kind, message)
        }
    }
}

pub(crate) fn load_endpoint(
    mode: crate::shared::application_paths::Mode,
    name: Option<&str>,
) -> Result<Endpoint, String> {
    if name.is_none()
        && let Ok(url) = std::env::var("SLOPD_URL")
    {
        // SLOPD_ENDPOINT may relocate the sidecar descriptor; SLOPD_URL would discard it.
        if mode == crate::shared::application_paths::Mode::Sidecar {
            return Err(
                "--sidecar selects the sidecar's descriptor, but SLOPD_URL overrides it; unset SLOPD_URL or drop --sidecar"
                    .into(),
            );
        }
        // Require paired overrides rather than accidentally discarding the descriptor's credential.
        let token = std::env::var("SLOPD_TOKEN").map_err(|_error| {
            "SLOPD_URL is set, but SLOPD_TOKEN is missing. Set it to a root or scoped token."
                .to_string()
        })?;
        if let Some(warning) = crate::cleartext::warning(&url) {
            eprintln!("{warning}");
        }
        return Ok(Endpoint {
            url,
            token,
            source: None,
        });
    }
    let path = mode.endpoint_path_for(name)?;
    read_descriptor(&path)
}

fn read_descriptor(path: &Path) -> Result<Endpoint, String> {
    let text =
        std::fs::read_to_string(path).map_err(|e| format!("reading {}: {e}", path.display()))?;
    let mut endpoint: Endpoint = crate::shared::secret_toml::from_str(&text)
        .map_err(|error| format!("parsing {}: {error}", path.display()))?;
    endpoint.source = Some(path.to_owned());
    Ok(endpoint)
}

pub(crate) fn request(
    endpoint: &Endpoint,
    session: &str,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> Result<Value, String> {
    send(endpoint, session, method, path, body, TIMEOUTS).map_err(|error| error.message)
}

pub(crate) fn send(
    endpoint: &Endpoint,
    session: &str,
    method: &str,
    path: &str,
    body: Option<Value>,
    timeouts: Timeouts,
) -> Result<Value, RequestError> {
    use FailureKind::{Invalid, Refused, Unauthorized, Unavailable};
    let url = format!("{}{}", endpoint.url.trim_end_matches('/'), path);
    let global = if method == "GET" {
        timeouts.read
    } else {
        timeouts.write
    };
    // Read the response body before handling an error status.
    // The body explains why the daemon rejected the request. The HTTP status alone cannot supply this detail.
    let mut res = match (method, body) {
        ("GET" | "DELETE", None) => {
            let request = if method == "GET" {
                ureq::get(&url)
            } else {
                ureq::delete(&url)
            };
            daemon_request(request, endpoint, session, timeouts.connect, global).call()
        }
        ("POST" | "PUT", Some(value)) => {
            let request = if method == "POST" {
                ureq::post(&url)
            } else {
                ureq::put(&url)
            };
            daemon_request(request, endpoint, session, timeouts.connect, global)
                .header("content-type", http_wire::CONTENT_TYPE)
                .send(
                    http_wire::encode_request(method, path, value)
                        .map_err(|e| RequestError::new(Invalid, e.to_string()))?,
                )
        }
        _ => {
            return Err(RequestError::new(
                Invalid,
                format!("unsupported request: {method}"),
            ));
        }
    }
    .map_err(|e| RequestError::new(transport_kind(&e), format!("request: {e}")))?;
    let status = res.status();
    let content_type = res
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let mut bytes = Vec::new();
    res.body_mut()
        .as_reader()
        .take(32 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| RequestError::new(Unavailable, format!("response: {e}")))?;
    if bytes.len() > 32 * 1024 * 1024 {
        return Err(RequestError::answered(Invalid, "response exceeds limit"));
    }
    let code = status.as_u16();
    let passing = status.is_server_error() || matches!(code, 408 | 429);
    if content_type != http_wire::CONTENT_TYPE {
        // Proxies answer with plain pages; only a daemon reply carries Protobuf.
        let kind = if passing || status.is_success() {
            Unavailable
        } else {
            Invalid
        };
        let message = format!("response {status}: expected Protobuf protocol 2");
        return Err(if passing {
            RequestError::answered(kind, message)
        } else {
            RequestError::new(kind, message)
        });
    }
    if !status.is_success() {
        let kind = match code {
            401 => Unauthorized,
            _ if passing => Unavailable,
            _ => Refused(code),
        };
        return Err(RequestError::answered(
            kind,
            wire::Error::decode(bytes.as_slice())
                .map(|e| e.error)
                .unwrap_or_else(|_| format!("refused: {status}")),
        ));
    }
    http_wire::decode_response(method, path, &bytes)
        .map_err(|e| RequestError::answered(Invalid, format!("response {status}: {e}")))
}

/// Credentials and limits every daemon request carries. Error statuses come back as
/// responses, so `send` can read the daemon's reason from the body.
fn daemon_request<B>(
    request: ureq::RequestBuilder<B>,
    endpoint: &Endpoint,
    session: &str,
    connect: Duration,
    global: Duration,
) -> ureq::RequestBuilder<B> {
    request
        .config()
        // The custom bearer header must never follow a redirect.
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_connect(Some(connect))
        .timeout_global(Some(global))
        .build()
        .header(TOKEN_HEADER, &endpoint.token)
        .header(SESSION_HEADER, session)
}

fn transport_kind(error: &ureq::Error) -> FailureKind {
    match error {
        ureq::Error::Io(_)
        | ureq::Error::Timeout(_)
        | ureq::Error::HostNotFound
        | ureq::Error::ConnectionFailed
        | ureq::Error::Protocol(_)
        | ureq::Error::BodyStalled => FailureKind::Unavailable,
        _ => FailureKind::Invalid,
    }
}

/// Report the caller's identity, daemon connection status, and pending task counts.
/// Include connection failures in the status value instead of returning an error.
pub(crate) fn status_value(endpoint: &Endpoint, session: &str, scope: StatusScope) -> Value {
    let mut out = serde_json::Map::new();
    out.insert("session".to_string(), json!(session));
    out.insert("endpoint".to_string(), json!(endpoint.url));
    let timeouts = match scope {
        StatusScope::Full => TIMEOUTS,
        StatusScope::Health => HEALTH_TIMEOUTS,
    };
    let health = send(
        endpoint,
        session,
        "GET",
        crate::shared::protocol::routes::HEALTH,
        None,
        timeouts,
    )
    .map_err(|error| error.message);
    match health {
        Ok(v) => {
            out.insert("daemon".to_string(), json!("ok"));
            out.insert(
                "version".to_string(),
                v.get("version").cloned().unwrap_or(Value::Null),
            );
        }
        Err(e) => {
            out.insert("daemon".to_string(), json!("unreachable"));
            out.insert("error".to_string(), json!(e));
            return Value::Object(out);
        }
    }
    if scope == StatusScope::Health {
        return Value::Object(out);
    }
    // The daemon matches direction by identity; the from/to labels go stale on rename.
    let open_count = |direction| -> Result<usize, String> {
        let v = request(endpoint, session, "GET", &task_list_path(direction), None)?;
        Ok(v.get("tasks").and_then(Value::as_array).map_or(0, |tasks| {
            tasks
                .iter()
                .filter(|t| {
                    !matches!(
                        t.get("status").and_then(Value::as_str).unwrap_or(""),
                        crate::shared::protocol::enums::task_status::DONE
                            | crate::shared::protocol::enums::task_status::FAILED
                            | crate::shared::protocol::enums::task_status::CANCELED
                    )
                })
                .count()
        }))
    };
    match open_count(TaskDirection::Received)
        .and_then(|waiting| Ok((waiting, open_count(TaskDirection::Sent)?)))
    {
        Ok((waiting, sent)) => {
            out.insert("waiting".to_string(), json!(waiting));
            out.insert("sent".to_string(), json!(sent));
        }
        Err(e) => {
            out.insert("error".to_string(), json!(e));
        }
    }
    Value::Object(out)
}

/// Whether a status value records an answer from the daemon.
pub(crate) fn daemon_answered(status: &Value) -> bool {
    status.get("daemon").and_then(Value::as_str) == Some("ok")
}

#[cfg(test)]
#[path = "http_tests.rs"]
mod tests;
