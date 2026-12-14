//! HTTP pairing, browser cookie admission and WebSocket origin policy.

use axum::Router;
use axum::extract::{Form, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use url::Url;

use super::App;
use crate::application::browser_sessions::{
    AdmitRefused, BrowserLease, PairingRefused, ProofCheck, SESSION_TTL, off_runtime,
};
use crate::shared::protocol::BROWSER_PROOF_HEADER;
use crate::shared::wire;

/// The session cookie's name, before its port suffix; see `cookie_name`.
const COOKIE: &str = "slopworld_browser";
/// Values of the session cookie tried per request. A page on a sibling port can plant
/// same-name cookies with longer paths, which browsers list first.
const MAX_COOKIE_VALUES: usize = 16;
/// The public URL browsers open; it may carry a path when a proxy serves the client
/// below one, such as `https://example.org/slopworld/`.
const URL_ENV: &str = "SLOPD_WEB_URL";

pub(crate) fn public_routes(app: App) -> Router {
    Router::new()
        .route("/pair", get(pair_page))
        .route("/pair/style.css", get(pair_style))
        .route("/pair/pair.js", get(pair_script))
        .route("/pair/exchange", post(exchange))
        .with_state(app)
}

#[derive(serde::Deserialize)]
struct PairingForm {
    code: String,
}

async fn exchange(
    State(app): State<App>,
    headers: HeaderMap,
    Form(form): Form<PairingForm>,
) -> Result<impl IntoResponse, StatusCode> {
    // 403 means only this origin refusal, before the code is read; the pair page
    // explains it, and the code stays valid for a trusted origin.
    let origin = browser_origin(&headers).ok_or_else(|| {
        tracing::info!(
            origin = header_str(&headers, header::ORIGIN).unwrap_or("none"),
            host = header_str(&headers, header::HOST).unwrap_or("none"),
            "Browser pairing refused: the origin is neither loopback nor SLOPD_WEB_URL"
        );
        StatusCode::FORBIDDEN
    })?;
    // Read generation and token together, or a racing rotation's session survives restart.
    let (generation, root_token) = app.config_authority.root_identity().await;
    let label = header_str(&headers, header::USER_AGENT)
        .unwrap_or("Browser")
        .to_owned();
    // A successful pairing saves the sessions file; keep that synced write off the runtime.
    let pairing = off_runtime(&app.services, move |sessions| {
        sessions.exchange(generation, &root_token, &form.code, &label)
    })
    .await
    .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?
    .map_err(|refused| match refused {
        // Distinct so the page can say to revoke a browser rather than retry the code.
        PairingRefused::Full => StatusCode::CONFLICT,
        PairingRefused::Rejected => StatusCode::UNAUTHORIZED,
    })?;
    let cookie = session_cookie(
        &cookie_name(&headers),
        &pairing.cookie,
        &origin,
        public_url().as_ref(),
    );
    let cookie = HeaderValue::from_str(&cookie)
        .map_err(|_invalid_cookie| StatusCode::INTERNAL_SERVER_ERROR)?;
    // The body is the proof: the pair page keeps it in its origin's storage, where no
    // other port of this host name can read it.
    Ok((
        [
            (header::SET_COOKIE, cookie),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            ),
        ],
        pairing.proof,
    ))
}

/// Cookies are scoped by host name and path, never by port, so two daemons reached on one
/// loopback host name (native and sidecar, or a tunnelled remote) would replace each
/// other's cookie under a shared name. The port the browser connected to, as `Host` names
/// it, tells them apart and is the same on the pairing request and every later one.
fn cookie_name(headers: &HeaderMap) -> String {
    let port = header_str(headers, header::HOST)
        .and_then(|host| host.parse::<axum::http::uri::Authority>().ok())
        .and_then(|authority| authority.port_u16());
    match port {
        Some(port) => format!("{COOKIE}_{port}"),
        // A default port: a proxy names the daemon by host and path instead.
        None => COOKIE.to_owned(),
    }
}

/// Scoped to the public path when pairing came through it; see notes/protocol-wire.md.
fn session_cookie(name: &str, token: &str, origin: &Url, public: Option<&Url>) -> String {
    let path = public
        .filter(|url| parse_origin(&url.origin().ascii_serialization()).as_ref() == Some(origin))
        .map_or("/", Url::path);
    let secure = if origin.scheme() == "https" {
        "; Secure"
    } else {
        ""
    };
    format!(
        "{name}={token}; Path={path}; HttpOnly; SameSite=Strict; Max-Age={}{secure}",
        SESSION_TTL.as_secs()
    )
}

/// A cookie-authenticated request: its lease, and the cookie to send back when the
/// request renewed the lease.
pub(crate) struct CookieAdmission {
    pub(crate) lease: BrowserLease,
    pub(crate) renewal: Option<HeaderValue>,
}

pub(crate) fn cookie_lease(
    app: &App,
    generation: u64,
    headers: &HeaderMap,
    method: &Method,
    path: &str,
) -> Result<CookieAdmission, AdmitRefused> {
    // The origin decides the renewed cookie's path, so only requests that carry one
    // (every write and socket upgrade) renew the lease.
    let origin = browser_origin(headers);
    if !matches!(*method, Method::GET | Method::HEAD) && origin.is_none() {
        return Err(AdmitRefused::NoSession);
    }
    // Refused before the cookie is looked at, so no other site or element learns of it.
    if !fetched_by_client(headers, method, path) {
        return Err(AdmitRefused::NoSession);
    }
    // Elements cannot send the proof; their routes serve only inert audio and fonts.
    let proof = if element_route(path) && matches!(*method, Method::GET | Method::HEAD) {
        ProofCheck::Exempt
    } else {
        presented_proof(headers, path).map_or(ProofCheck::Missing, ProofCheck::Presented)
    };
    let name = cookie_name(headers);
    let tokens = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|item| item.trim().split_once('='))
        .filter(|(cookie, _)| *cookie == name)
        .map(|(_, value)| value)
        .take(MAX_COOKIE_VALUES);
    let admission =
        app.services
            .browser_sessions
            .admit(generation, tokens, proof, origin.is_some())?;
    let renewal = admission.renewed.zip(origin).and_then(|(token, origin)| {
        HeaderValue::from_str(&session_cookie(
            &name,
            &token,
            &origin,
            public_url().as_ref(),
        ))
        .ok()
    });
    Ok(CookieAdmission {
        lease: admission.lease,
        renewal,
    })
}

/// Reason codes in the `Error` body of a browser's 401, read by the client's
/// `transport/pairingRequired.ts` to say why the browser must pair again.
const SESSION_ENDED: &str = "browser-session-ended";
const PROOF_MISSING: &str = "browser-proof-missing";

/// The 401 for a cookie request no session admits.
pub(crate) fn refusal(refused: AdmitRefused) -> Response {
    let error = match refused {
        AdmitRefused::NoSession => SESSION_ENDED,
        AdmitRefused::ProofMissing => PROOF_MISSING,
    };
    (
        StatusCode::UNAUTHORIZED,
        super::Proto(wire::Error {
            error: error.to_owned(),
        }),
    )
        .into_response()
}

/// The origin-bound proof: a header on fetches, and on the socket a subprotocol named
/// `<header>.<proof>`, because a browser WebSocket cannot set headers.
fn presented_proof<'a>(headers: &'a HeaderMap, path: &str) -> Option<&'a str> {
    if path != crate::shared::protocol::WS_PATH {
        return header_str(headers, BROWSER_PROOF_HEADER);
    }
    headers
        .get_all(header::SEC_WEBSOCKET_PROTOCOL)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .find_map(|protocol| {
            protocol
                .trim()
                .strip_prefix(BROWSER_PROOF_HEADER)?
                .strip_prefix('.')
        })
}

const FETCH_SITE: &str = "sec-fetch-site";
const FETCH_DEST: &str = "sec-fetch-dest";
const FETCH_MODE: &str = "sec-fetch-mode";
/// Sent by every client fetch; not CORS-safelisted, so forms, pings and elements cannot.
const CLIENT_CONTENT_TYPE: &str = "application/x-protobuf";

/// Whether a cookie request came from the client itself, not a Markdown image, link, ping
/// or sibling port. `Sec-Fetch-Site` decides when present, else `legacy_proof`.
fn fetched_by_client(headers: &HeaderMap, method: &Method, path: &str) -> bool {
    if path == crate::shared::protocol::WS_PATH {
        return true;
    }
    match header_str(headers, FETCH_SITE) {
        Some("same-origin") => fetch_metadata_allows(headers, path),
        Some(_other_site) => false,
        None => legacy_proof(headers, method, path),
    }
}

/// Routes loaded by elements, which cannot set headers: `<audio>` relay and `FontFace` fonts.
fn element_route(path: &str) -> bool {
    path.starts_with("/media/") || path.starts_with("/api/fonts/")
}

/// Client destinations; the mode check refuses `<a ping>` (empty destination, `no-cors`).
fn fetch_metadata_allows(headers: &HeaderMap, path: &str) -> bool {
    let Some(destination) = header_str(headers, FETCH_DEST) else {
        return false;
    };
    if destination == "empty" {
        return matches!(
            header_str(headers, FETCH_MODE),
            Some("cors" | "same-origin")
        );
    }
    let elements: &[&str] = if path.starts_with("/media/") {
        &["audio", "video"]
    } else if path.starts_with("/api/fonts/") {
        &["font"]
    } else {
        &[]
    };
    elements.contains(&destination)
}

/// Proof for engines without Fetch Metadata: the client's content type, or for element-route
/// GETs a `Referer` from the client's origin. Those routes serve only inert audio and fonts.
fn legacy_proof(headers: &HeaderMap, method: &Method, path: &str) -> bool {
    if header_str(headers, header::CONTENT_TYPE)
        .is_some_and(|value| value.eq_ignore_ascii_case(CLIENT_CONTENT_TYPE))
    {
        return true;
    }
    matches!(*method, Method::GET | Method::HEAD)
        && element_route(path)
        && header_str(headers, header::REFERER)
            .and_then(|referer| Url::parse(referer).ok())
            .and_then(|referer| parse_origin(&referer.origin().ascii_serialization()))
            .is_some_and(|origin| trusted_origin(&origin, headers))
}

/// Native token clients send no Origin. A token socket that does carry one came through
/// a browser, so it needs the browser's trusted Origin: Origin equal to Host alone is what
/// a DNS-rebound page presents through a token-injecting proxy. The dev proxy checks Host
/// and Origin itself and strips the Origin (`web/vite.config.ts`).
pub(super) fn ws_origin_allowed(headers: &HeaderMap, browser: bool) -> bool {
    if !browser && !headers.contains_key(header::ORIGIN) {
        return true;
    }
    browser_origin(headers).is_some()
}

fn browser_origin(headers: &HeaderMap) -> Option<Url> {
    header_origin(headers).filter(|origin| trusted_origin(origin, headers))
}

fn trusted_origin(origin: &Url, headers: &HeaderMap) -> bool {
    configured_origin().is_some_and(|configured| configured == *origin)
        || (origin.scheme() == "http" && is_loopback(origin) && matches_authority(origin, headers))
}

fn matches_authority(origin: &Url, headers: &HeaderMap) -> bool {
    let Some(host) = header_str(headers, header::HOST) else {
        return false;
    };
    let Ok(authority) = host.parse::<axum::http::uri::Authority>() else {
        return false;
    };
    parse_origin(&format!("{}://{authority}", origin.scheme())).is_some_and(|host| host == *origin)
}

fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Domain("localhost")) => true,
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        _ => false,
    }
}

/// The configured public URL, its path ending in `/`.
pub(crate) fn public_url() -> Option<Url> {
    parse_public_url(&std::env::var(URL_ENV).ok()?)
}

fn parse_public_url(value: &str) -> Option<Url> {
    let mut url = Url::parse(value).ok()?;
    let valid = (url.scheme() == "https" || (url.scheme() == "http" && is_loopback(&url)))
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none();
    if !valid {
        return None;
    }
    if !url.path().ends_with('/') {
        url.set_path(&format!("{}/", url.path()));
    }
    Some(url)
}

fn configured_origin() -> Option<Url> {
    parse_origin(&public_url()?.origin().ascii_serialization())
}

fn header_origin(headers: &HeaderMap) -> Option<Url> {
    parse_origin(header_str(headers, header::ORIGIN)?)
}

fn header_str(headers: &HeaderMap, name: impl header::AsHeaderName) -> Option<&str> {
    headers.get(name)?.to_str().ok()
}

fn parse_origin(origin: &str) -> Option<Url> {
    let parsed = Url::parse(origin).ok()?;
    (matches!(parsed.scheme(), "http" | "https")
        && parsed.host().is_some()
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.path() == "/"
        && parsed.query().is_none()
        && parsed.fragment().is_none())
    .then_some(parsed)
}

async fn pair_page() -> Response {
    pair_asset(
        "text/html; charset=utf-8",
        include_str!("../../../web/src/pairing/index.html"),
    )
}

async fn pair_style() -> Response {
    pair_asset(
        "text/css; charset=utf-8",
        include_str!("../../../web/src/pairing/style.css"),
    )
}

async fn pair_script() -> Response {
    pair_asset(
        "text/javascript; charset=utf-8",
        include_str!("../../../web/src/pairing/pair.js"),
    )
}

fn pair_asset(content_type: &'static str, body: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "no-referrer"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
            ),
        ],
        body,
    )
        .into_response()
}

#[cfg(test)]
#[path = "browser_auth_tests.rs"]
mod tests;
