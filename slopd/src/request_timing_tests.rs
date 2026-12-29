use super::*;

use axum::Router;
use axum::body::Body;
use axum::middleware;
use axum::routing::get;
use tower::ServiceExt;

const STEP: Duration = Duration::from_millis(20);

fn header_ms(header: &str, name: &str) -> f64 {
    header
        .split(", ")
        .find_map(|metric| metric.strip_prefix(&format!("{name};dur=")))
        .and_then(|value| value.parse().ok())
        .unwrap_or_else(|| panic!("{name} missing from {header}"))
}

#[tokio::test]
async fn measuring_outside_a_request_only_awaits() {
    assert_eq!(measure(Phase::Lock, async { 7 }).await, 7);
    assert!(CURRENT.try_with(|_| ()).is_err());
}

#[tokio::test]
async fn nested_phases_are_not_counted_twice() {
    let phases = Arc::new(Phases::default());
    let started = Instant::now();
    CURRENT
        .scope(phases.clone(), async {
            measure(Phase::Reload, async {
                measure(Phase::Lock, tokio::time::sleep(STEP)).await;
                tokio::time::sleep(STEP).await;
            })
            .await;
        })
        .await;
    let total = crate::clock::duration_us(started.elapsed());
    let lock = phases.lock_us.load(Ordering::Relaxed);
    let reload = phases.reload_us.load(Ordering::Relaxed);
    let step = crate::clock::duration_us(STEP);
    assert!(lock >= step, "lock {lock}");
    assert!(reload >= step, "reload {reload}");
    // Without subtraction, reload would include the nested lock wait as well, and the two
    // would add up to more than the time that passed.
    assert!(
        lock + reload <= total,
        "lock {lock} reload {reload} total {total}"
    );
}

#[test]
fn header_reports_milliseconds_and_saturates_the_remainder() {
    let breakdown = Breakdown {
        total_us: 1_500,
        lock_us: 1_000,
        reload_us: 250,
        body_us: 2_000,
    };
    assert_eq!(breakdown.app_us(), 0);
    assert_eq!(
        breakdown.header(),
        "lock;dur=1.000, reload;dur=0.250, body;dur=2.000, app;dur=0.000, total;dur=1.500"
    );
}

#[tokio::test]
async fn layer_names_the_route_and_splits_lock_wait_from_handler_time() {
    async fn handler() -> &'static str {
        measure(Phase::Lock, tokio::time::sleep(STEP)).await;
        tokio::time::sleep(STEP).await;
        "ok"
    }
    let app = Router::new()
        .route("/api/items/:id", get(handler))
        .layer(middleware::from_fn(track));
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/items/7")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let header = response
        .headers()
        .get("server-timing")
        .and_then(|value| value.to_str().ok())
        .unwrap()
        .to_string();
    let step = STEP.as_secs_f64() * 1000.0;
    assert!(header_ms(&header, "lock") >= step, "{header}");
    assert!(header_ms(&header, "app") >= step, "{header}");
    assert!(
        header_ms(&header, "total")
            >= header_ms(&header, "lock") + header_ms(&header, "app") - 0.01,
        "{header}"
    );
    assert_eq!(header_ms(&header, "body"), 0.0);
}

#[tokio::test]
async fn unmatched_requests_still_carry_timing() {
    let app = Router::<()>::new()
        .route("/api/known", get(|| async { "ok" }))
        .layer(middleware::from_fn(track));
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/other")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    // Router::layer also wraps the fallback; such requests are logged as `unmatched`.
    assert_eq!(response.status(), axum::http::StatusCode::NOT_FOUND);
    assert!(response.headers().get("server-timing").is_some());
}

#[test]
fn interned_names_are_stable() {
    let first = intern("http", "GET /api/git");
    let second = intern("http", "GET /api/git");
    assert!(std::ptr::eq(first, second));
    assert_eq!(first, "http GET /api/git");
}

/// A request that is cancelled before its response leaves the in-flight list too.
#[tokio::test]
async fn a_cancelled_request_leaves_the_in_flight_list() {
    async fn handler() -> &'static str {
        std::future::pending::<()>().await;
        "never"
    }
    let app = Router::new()
        .route("/api/in-flight-probe", get(handler))
        .layer(middleware::from_fn(track));
    // Its cancellation reaches the same log callsite as the test below; hitting it with no
    // subscriber while that test captures can cache the callsite as disabled for both.
    let (_guard, _logs) = crate::test_support::capture_logs();
    let probe = |list: Vec<String>| {
        list.iter()
            .any(|request| request.starts_with("GET /api/in-flight-probe "))
    };
    let request = tokio::spawn(
        app.oneshot(
            Request::builder()
                .uri("/api/in-flight-probe")
                .body(Body::empty())
                .unwrap(),
        ),
    );
    tokio::time::timeout(Duration::from_secs(20), async {
        while !probe(in_flight()) {
            tokio::time::sleep(STEP).await;
        }
    })
    .await
    .expect("the running request is listed");
    request.abort();
    drop(request.await);
    assert!(!probe(in_flight()), "{:?}", in_flight());
}

/// The client gave up before the response: the drop guard logs what `track` never reached.
#[tokio::test]
async fn a_cancelled_request_is_logged_with_its_route() {
    async fn handler() -> &'static str {
        std::future::pending::<()>().await;
        "never"
    }
    let app = Router::new()
        .route("/api/cancel-probe", get(handler))
        .route("/api/done-probe", get(|| async { "ok" }))
        .layer(middleware::from_fn(track));
    let (_guard, logs) = crate::test_support::capture_logs();
    app.clone()
        .oneshot(
            Request::builder()
                .uri("/api/done-probe")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let request = tokio::spawn(
        app.oneshot(
            Request::builder()
                .uri("/api/cancel-probe")
                .body(Body::empty())
                .unwrap(),
        ),
    );
    tokio::time::timeout(Duration::from_secs(20), async {
        while !in_flight()
            .iter()
            .any(|request| request.starts_with("GET /api/cancel-probe "))
        {
            tokio::time::sleep(STEP).await;
        }
    })
    .await
    .expect("the running request is listed");
    tokio::time::sleep(STEP).await;
    request.abort();
    drop(request.await);
    let cancelled = logs.lines("cancelled request");
    assert_eq!(cancelled.len(), 1, "{cancelled:#?}");
    assert!(
        cancelled[0].contains("/api/cancel-probe"),
        "{}",
        cancelled[0]
    );
    assert!(cancelled[0].contains("method=GET"), "{}", cancelled[0]);
}

#[test]
fn methods_a_client_invents_share_one_perf_name() {
    use axum::http::Method;
    assert_eq!(perf_key(&Method::PATCH, "/api/x"), "PATCH /api/x");
    for invented in ["M1", "M2", "get"] {
        let method = Method::from_bytes(invented.as_bytes()).unwrap();
        assert_eq!(perf_key(&method, "/api/x"), "OTHER /api/x");
    }
}
