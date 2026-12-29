//! Per-request latency attribution for the HTTP API.
//!
//! The outer [`track`] layer times each request from routing to response headers and splits
//! the total into disjoint phases: waiting for the session boundary (`lock`), configuration
//! reloads admitted with the request (`reload`), buffering the request body (`body`), and the
//! remainder (`app`). The session boundary ([`crate::session`]) and the configuration
//! admission ([`crate::application`]) report their phases through [`measure`]; outside a
//! tracked request it is a plain await.
//!
//! The split is returned in a `Server-Timing` header, so browser developer tools and the HTTP
//! benchmark see it per request. Every request logs at debug level under `slopd::requests`;
//! slow ones log at info. A request dropped before its response (the client disconnected or
//! gave up) logs as `cancelled request` from a drop guard, at info once it is slow. With
//! `SLOPWORLD_DEBUG` set, `perf` aggregates totals and lock waits per route.
//!
//! [`current_request`] names the running request, so the session boundary can attribute a
//! long hold to its route.
//!
//! Work that a handler moves to a spawned task loses the task-local scope, so a boundary
//! acquired there counts as `app`, not `lock`.
//!
//! [`in_flight`] lists the requests still running, so a shutdown that gives up waiting can
//! name them.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::extract::{MatchedPath, Request};
use axum::http::HeaderValue;
use axum::middleware::Next;
use axum::response::Response;

/// Requests slower than this log at info level even without debug logging.
pub(crate) const SLOW_REQUEST: Duration = Duration::from_secs(1);

tokio::task_local! {
    static CURRENT: Arc<Phases>;
}

/// A measured part of one request. Phases are disjoint: a nested lock wait is not also
/// counted as part of the reload or body phase around it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Lock,
    Reload,
    Body,
}

#[derive(Default)]
struct Phases {
    /// `METHOD route`, as logs and [`in_flight`] name the request.
    label: String,
    lock_us: AtomicU64,
    reload_us: AtomicU64,
    body_us: AtomicU64,
}

impl Phases {
    fn slot(&self, phase: Phase) -> &AtomicU64 {
        match phase {
            Phase::Lock => &self.lock_us,
            Phase::Reload => &self.reload_us,
            Phase::Body => &self.body_us,
        }
    }

    fn total_us(&self) -> u64 {
        self.lock_us.load(Ordering::Relaxed)
            + self.reload_us.load(Ordering::Relaxed)
            + self.body_us.load(Ordering::Relaxed)
    }
}

/// Time `operation` as `phase` of the current request, if any. The operation is boxed so
/// wrapping a large future, such as a reload, does not grow every caller's future.
pub(crate) async fn measure<F: Future>(phase: Phase, operation: F) -> F::Output {
    let operation = Box::pin(operation);
    let Ok(phases) = CURRENT.try_with(Arc::clone) else {
        return operation.await;
    };
    let nested_before = phases.total_us();
    let started = Instant::now();
    let output = operation.await;
    let elapsed = crate::clock::duration_us(started.elapsed());
    // Other phases recorded meanwhile already own their share of this interval.
    let nested = phases.total_us().saturating_sub(nested_before);
    phases
        .slot(phase)
        .fetch_add(elapsed.saturating_sub(nested), Ordering::Relaxed);
    output
}

/// `METHOD route` of the tracked request this task serves, if any.
pub(crate) fn current_request() -> Option<String> {
    CURRENT.try_with(|phases| phases.label.clone()).ok()
}

/// One finished request's attribution, in microseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Breakdown {
    pub(crate) total_us: u64,
    pub(crate) lock_us: u64,
    pub(crate) reload_us: u64,
    pub(crate) body_us: u64,
}

impl Breakdown {
    fn of(phases: &Phases, total: Duration) -> Self {
        Self {
            total_us: crate::clock::duration_us(total),
            lock_us: phases.lock_us.load(Ordering::Relaxed),
            reload_us: phases.reload_us.load(Ordering::Relaxed),
            body_us: phases.body_us.load(Ordering::Relaxed),
        }
    }

    pub(crate) fn app_us(&self) -> u64 {
        self.total_us
            .saturating_sub(self.lock_us + self.reload_us + self.body_us)
    }

    /// `Server-Timing` metrics in milliseconds, as browsers display them.
    pub(crate) fn header(&self) -> String {
        [
            ("lock", self.lock_us),
            ("reload", self.reload_us),
            ("body", self.body_us),
            ("app", self.app_us()),
            ("total", self.total_us),
        ]
        .iter()
        .map(|(name, micros)| format!("{name};dur={}", millis(*micros)))
        .collect::<Vec<_>>()
        .join(", ")
    }
}

fn millis(micros: u64) -> String {
    format!("{}.{:03}", micros / 1000, micros % 1000)
}

/// Outer API layer. It must sit inside routing so the matched route template is known.
pub(crate) async fn track(req: Request, next: Next) -> Response {
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map_or_else(|| "unmatched".to_string(), |path| path.as_str().to_string());
    let method = req.method().clone();
    let phases = Arc::new(Phases {
        label: format!("{method} {route}"),
        ..Phases::default()
    });
    let started = Instant::now();
    let running = Running::enter(&method, &route, phases.clone(), started);
    let mut response = CURRENT.scope(phases.clone(), next.run(req)).await;
    running.complete();
    let breakdown = Breakdown::of(&phases, started.elapsed());

    if let Ok(value) = HeaderValue::from_str(&breakdown.header()) {
        response.headers_mut().append("server-timing", value);
    }
    let status = response.status().as_u16();
    if breakdown.total_us >= crate::clock::duration_us(SLOW_REQUEST) {
        tracing::info!(
            target: "slopd::requests",
            %method, route, status,
            total_ms = millis(breakdown.total_us),
            lock_ms = millis(breakdown.lock_us),
            reload_ms = millis(breakdown.reload_us),
            body_ms = millis(breakdown.body_us),
            "slow request"
        );
    } else {
        tracing::debug!(
            target: "slopd::requests",
            %method, route, status,
            total_ms = millis(breakdown.total_us),
            lock_ms = millis(breakdown.lock_us),
            reload_ms = millis(breakdown.reload_us),
            body_ms = millis(breakdown.body_us),
            "request"
        );
    }
    if crate::perf::enabled() {
        let key = perf_key(&method, &route);
        crate::perf::observe(
            intern("http", &key),
            Duration::from_micros(breakdown.total_us),
        );
        if breakdown.lock_us > 0 {
            crate::perf::observe(
                intern("http-lock", &key),
                Duration::from_micros(breakdown.lock_us),
            );
        }
        crate::perf::maybe_report();
    }
    response
}

/// Requests between routing and response headers, by entry number.
fn running() -> &'static Mutex<HashMap<u64, (String, Instant)>> {
    static RUNNING: OnceLock<Mutex<HashMap<u64, (String, Instant)>>> = OnceLock::new();
    RUNNING.get_or_init(Default::default)
}

/// Registered while a request runs. A request dropped before its response (hyper drops the
/// service future when the client disconnects) leaves on drop as well, and logs there,
/// because [`track`] never reaches its own log line.
struct Running {
    id: u64,
    method: axum::http::Method,
    route: String,
    phases: Arc<Phases>,
    started: Instant,
    completed: bool,
}

impl Running {
    fn enter(
        method: &axum::http::Method,
        route: &str,
        phases: Arc<Phases>,
        started: Instant,
    ) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        running()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(id, (phases.label.clone(), started));
        Self {
            id,
            method: method.clone(),
            route: route.to_owned(),
            phases,
            started,
            completed: false,
        }
    }

    /// The handler produced a response; [`track`] logs it.
    fn complete(mut self) {
        self.completed = true;
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        running()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.id);
        if self.completed {
            return;
        }
        // Work moved to an owned task may still be running; this names the request that
        // started it, which the boundary's long-hold line cannot join on its own. A phase still
        // awaited at cancellation (such as a lock wait) has not been added yet.
        let breakdown = Breakdown::of(&self.phases, self.started.elapsed());
        let (method, route) = (&self.method, self.route.as_str());
        if breakdown.total_us >= crate::clock::duration_us(SLOW_REQUEST) {
            tracing::info!(
                target: "slopd::requests",
                %method, route,
                total_ms = millis(breakdown.total_us),
                lock_ms = millis(breakdown.lock_us),
                reload_ms = millis(breakdown.reload_us),
                body_ms = millis(breakdown.body_us),
                "cancelled request"
            );
        } else {
            tracing::debug!(
                target: "slopd::requests",
                %method, route,
                total_ms = millis(breakdown.total_us),
                lock_ms = millis(breakdown.lock_us),
                reload_ms = millis(breakdown.reload_us),
                body_ms = millis(breakdown.body_us),
                "cancelled request"
            );
        }
    }
}

/// Requests still running, oldest first, as `METHOD route (age)`.
pub(crate) fn in_flight() -> Vec<String> {
    let running = running()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut entries = running.values().collect::<Vec<_>>();
    entries.sort_by_key(|(_, started)| *started);
    entries
        .into_iter()
        .map(|(label, started)| format!("{label} ({:.1}s)", started.elapsed().as_secs_f64()))
        .collect()
}

/// The client picks the method, before authentication and of any length, so every method
/// outside the standard ones shares one key.
fn perf_key(method: &axum::http::Method, route: &str) -> String {
    use axum::http::Method;
    let method = match *method {
        Method::GET
        | Method::POST
        | Method::PUT
        | Method::DELETE
        | Method::PATCH
        | Method::HEAD
        | Method::OPTIONS
        | Method::CONNECT
        | Method::TRACE => method.as_str(),
        _ => "OTHER",
    };
    format!("{method} {route}")
}

/// `perf` names are static. Route templates and the methods of [`perf_key`] are small fixed
/// sets, so leaking one name per method, route and lane is bounded.
fn intern(lane: &str, key: &str) -> &'static str {
    static NAMES: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let name = format!("{lane} {key}");
    let mut names = NAMES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(interned) = names.get(&name) {
        return interned;
    }
    let interned: &'static str = Box::leak(name.clone().into_boxed_str());
    names.insert(name, interned);
    interned
}

#[cfg(test)]
#[path = "request_timing_tests.rs"]
mod tests;
