//! HTTP pairing, browser cookie admission and WebSocket origin policy.

use axum::Router;
use axum::extract::{Form, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use url::Url;

use super::App;
use crate::application::browser_sessions::{BrowserLease, SESSION_TTL};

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
    let generation = app.config_authority.root_generation();
    let root_token = app
        .config_authority
        .read_config()
        .await
        .daemon
        .token
        .clone();
    let label = header_str(&headers, header::USER_AGENT).unwrap_or("Browser");
    let token = app
        .services
        .browser_sessions
        .exchange(generation, &root_token, &form.code, label)
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let secure = if origin.scheme() == "https" {
        "; Secure"
    } else {
        ""
    };
    let cookie = format!(
        "{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}{secure}",
        SESSION_TTL.as_secs()
    );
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

pub(crate) fn cookie_lease(
    app: &App,
    generation: u64,
    headers: &HeaderMap,
    method: &Method,
) -> Option<BrowserLease> {
    if !matches!(*method, Method::GET | Method::HEAD) {
        browser_origin(headers)?;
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
    let origin = header_origin(headers)?;
    if configured_origin().is_some_and(|configured| configured == origin)
        || (origin.scheme() == "http"
            && is_loopback(&origin)
            && matches_authority(&origin, headers))
    {
        Some(origin)
    } else {
        None
    }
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

fn header_str(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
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
