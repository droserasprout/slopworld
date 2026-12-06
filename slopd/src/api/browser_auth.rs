//! HTTP pairing, browser cookie admission and WebSocket origin policy.

use axum::Router;
use axum::extract::{Form, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use url::Url;

use super::App;
use crate::application::browser_sessions::{BrowserLease, PairingRefused, SESSION_TTL};

const COOKIE: &str = "slopworld_browser";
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
    let origin = browser_origin(&headers).ok_or(StatusCode::FORBIDDEN)?;
    // A pairing racing a rotation must not record the new token's hash under the old
    // generation: that session would survive a restart under the rotated token.
    let (generation, root_token) = app.config_authority.root_identity().await;
    let label = header_str(&headers, header::USER_AGENT).unwrap_or("Browser");
    let token = app
        .services
        .browser_sessions
        .exchange(generation, &root_token, &form.code, label)
        .map_err(|refused| match refused {
            // Distinct so the page can say to revoke a browser rather than retry the code.
            PairingRefused::Full => StatusCode::CONFLICT,
            PairingRefused::Rejected => StatusCode::UNAUTHORIZED,
        })?;
    let cookie = session_cookie(&token, &origin, public_url().as_ref());
    let cookie = HeaderValue::from_str(&cookie)
        .map_err(|_invalid_cookie| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok((
        StatusCode::NO_CONTENT,
        [
            (header::SET_COOKIE, cookie),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
    ))
}

/// The session cookie for a pairing made from `origin`.
///
/// A proxy that serves the client below a path shares its origin with other apps, so
/// the cookie is limited to the configured public path when pairing came through it.
/// Cookies ignore ports, so on a loopback host every other local server still receives
/// it; notes/protocol-wire.md records that trap.
fn session_cookie(token: &str, origin: &Url, public: Option<&Url>) -> String {
    let path = public
        .filter(|url| parse_origin(&url.origin().ascii_serialization()).as_ref() == Some(origin))
        .map_or("/", Url::path);
    let secure = if origin.scheme() == "https" {
        "; Secure"
    } else {
        ""
    };
    format!(
        "{COOKIE}={token}; Path={path}; HttpOnly; SameSite=Strict; Max-Age={}{secure}",
        SESSION_TTL.as_secs()
    )
}

pub(crate) fn cookie_lease(
    app: &App,
    generation: u64,
    headers: &HeaderMap,
    method: &Method,
    path: &str,
) -> Option<BrowserLease> {
    if !matches!(*method, Method::GET | Method::HEAD) {
        browser_origin(headers)?;
    }
    if !fetched_by_client(headers, method, path) {
        return None;
    }
    let token = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|item| item.trim().split_once('='))
        .find_map(|(name, value)| (name == COOKIE).then_some(value))?;
    app.services.browser_sessions.resolve(generation, token)
}

const FETCH_SITE: &str = "sec-fetch-site";
const FETCH_DEST: &str = "sec-fetch-dest";
const FETCH_MODE: &str = "sec-fetch-mode";
/// The content type the client's API fetches always send. It is not CORS-safelisted,
/// so forms, `ping`, element loads and navigations cannot carry it, and a fetch from a
/// sibling origin needs a preflight the daemon never answers.
const CLIENT_CONTENT_TYPE: &str = "application/x-protobuf";

/// Whether a cookie request proves it came from the client's own requests.
///
/// The `SameSite=Strict` cookie still rides on same-site subresources and same-origin
/// navigations: an `<img>` in agent-written Markdown, a page on a sibling `localhost`
/// port, a clicked link or an `<a ping>`. Those must not reach root handlers, GETs
/// included. Browsers send Fetch Metadata to every potentially trustworthy origin,
/// which pairing already requires (https or loopback http), so when `Sec-Fetch-Site`
/// is present it decides. Older engines (Safari before 16.4, Firefox before 90) send
/// none; they fall back to `legacy_proof`. The WebSocket upgrade checks `Origin`
/// itself (`ws_origin_allowed`).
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

/// Routes the client loads through elements, which cannot set request headers:
/// `<audio>` for the media relay and `FontFace` for font objects.
fn element_route(path: &str) -> bool {
    path.starts_with("/media/") || path.starts_with("/api/fonts/")
}

/// A same-origin request must use a destination the client itself uses: `fetch`
/// (empty, in `cors` or `same-origin` mode) for the API, plus `<audio>` for the media
/// relay and `FontFace` for font objects. The mode check refuses `<a ping>`, whose
/// destination is also empty but whose mode is `no-cors`.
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

/// Proof for engines without Fetch Metadata. API fetches carry the client's content
/// type. Element loads cannot, so a GET of an element route instead needs a `Referer`
/// from the client's own origin, which sibling ports and other sites cannot send.
/// Those routes only serve inert audio and immutable font bytes.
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

pub(super) fn ws_origin_allowed(headers: &HeaderMap, browser: bool) -> bool {
    if browser {
        return browser_origin(headers).is_some();
    }
    if !headers.contains_key(header::ORIGIN) {
        return true;
    }
    header_origin(headers).is_some_and(|origin| {
        matches_authority(&origin, headers) || configured_origin().is_some_and(|url| url == origin)
    })
}

fn browser_origin(headers: &HeaderMap) -> Option<Url> {
    header_origin(headers).filter(|origin| trusted_origin(origin, headers))
}

/// The configured public origin, or a loopback http origin that matches `Host`.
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
