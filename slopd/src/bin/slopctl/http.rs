//! CLI endpoint credentials, bounded Protobuf transport, and connection status projection.
//! Request failures carry a class so long waits in `commands::task` can retry transient ones.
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
    /// The descriptor this endpoint was read from; environment overrides have none.
    #[serde(skip)]
    pub(crate) source: Option<PathBuf>,
}

impl Endpoint {
    /// Re-read the descriptor, for example after the daemon rotated its token.
    /// Returns `None` when the endpoint came from the environment.
    pub(crate) fn reload(&self) -> Option<Result<Self, String>> {
        self.source.as_deref().map(read_descriptor)
    }
}

/// Bounds for one request. Without them a half-open connection blocks forever.
#[derive(Clone, Copy)]
pub(crate) struct Timeouts {
    pub(crate) connect: Duration,
    /// Reads return quickly; mutations can create worktrees or upload attachments.
    pub(crate) read: Duration,
    pub(crate) write: Duration,
}

pub(crate) const TIMEOUTS: Timeouts = Timeouts {
    connect: Duration::from_secs(10),
    read: Duration::from_secs(60),
    write: Duration::from_secs(600),
};

/// Why a request failed, so callers that wait can tell a passing outage from a refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FailureKind {
    /// No usable reply: connection errors, timeouts, gateway pages, and daemon 5xx.
    Unavailable,
    /// The daemon rejected the credential.
    Unauthorized,
    /// The daemon refused the request with this HTTP status.
    Refused(u16),
    /// The request or reply was malformed; repeating it cannot help.
    Invalid,
}

#[derive(Debug)]
pub(crate) struct RequestError {
    pub(crate) kind: FailureKind,
    pub(crate) message: String,
    /// The reply shows a daemon at the URL, or a gateway in front of one: a Protobuf
    /// reply, or a passing 5xx/408/429 status. Other pages (an SPA fallback, a captive
    /// portal) do not, so a wrong URL still fails fast.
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
        // Require paired overrides rather than accidentally discarding the descriptor's credential.
        let token = std::env::var("SLOPD_TOKEN").map_err(|_error| {
            "SLOPD_URL is set, but SLOPD_TOKEN is missing. Set it to a root or scoped token."
                .to_string()
        })?;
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
    // TOML errors quote the offending source line, which may be the token line.
    let mut endpoint: Endpoint = toml::from_str(&text)
        .map_err(|_error| format!("parsing {}: invalid endpoint descriptor", path.display()))?;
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
            request
                .config()
                // The custom bearer header must never follow a redirect.
                .max_redirects(0)
                .http_status_as_error(false)
                .timeout_connect(Some(timeouts.connect))
                .timeout_global(Some(global))
                .build()
                .header(TOKEN_HEADER, &endpoint.token)
                .header(SESSION_HEADER, session)
                .call()
        }
        ("POST" | "PUT", Some(value)) => {
            let request = if method == "POST" {
                ureq::post(&url)
            } else {
                ureq::put(&url)
            };
            request
                .config()
                // The custom bearer header must never follow a redirect.
                .max_redirects(0)
                .http_status_as_error(false)
                .timeout_connect(Some(timeouts.connect))
                .timeout_global(Some(global))
                .build()
                .header(TOKEN_HEADER, &endpoint.token)
                .header(SESSION_HEADER, session)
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
    // Gateways and restarting daemons answer briefly with 5xx or rate limits.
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

/// Connection-level failures are passing; local configuration errors are not.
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
pub(crate) fn status_value(endpoint: &Endpoint, session: &str) -> Value {
    let mut out = serde_json::Map::new();
    out.insert("session".to_string(), json!(session));
    out.insert("endpoint".to_string(), json!(endpoint.url));
    match request(
        endpoint,
        session,
        "GET",
        crate::shared::protocol::routes::HEALTH,
        None,
    ) {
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
    match request(
        endpoint,
        session,
        "GET",
        crate::shared::protocol::routes::TASKS,
        None,
    ) {
        Ok(v) => {
            let tasks = v
                .get("tasks")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let open = |t: &Value| {
                !matches!(
                    t.get("status").and_then(Value::as_str).unwrap_or(""),
                    crate::shared::protocol::enums::task_status::DONE
                        | crate::shared::protocol::enums::task_status::FAILED
                        | crate::shared::protocol::enums::task_status::CANCELED
                )
            };
            out.insert(
                "waiting".to_string(),
                json!(
                    tasks
                        .iter()
                        .filter(|t| t.get("to").and_then(Value::as_str) == Some(session) && open(t))
                        .count()
                ),
            );
            out.insert(
                "sent".to_string(),
                json!(
                    tasks
                        .iter()
                        .filter(
                            |t| t.get("from").and_then(Value::as_str) == Some(session) && open(t)
                        )
                        .count()
                ),
            );
        }
        Err(e) => {
            out.insert("error".to_string(), json!(e));
        }
    }
    Value::Object(out)
}

#[cfg(test)]
#[path = "http_tests.rs"]
mod tests;
