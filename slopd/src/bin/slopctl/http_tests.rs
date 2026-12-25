use super::*;
use crate::shared::application_paths::Mode;
use crate::tests::http_fixture::{serve, serve_raw, serve_sequence, serve_truncated};

#[test]
fn endpoint_credentials_follow_overrides_and_report_descriptor_failures() {
    const CASE: &str = "SLOPCTL_ENDPOINT_TEST_CASE";
    if let Ok(case) = std::env::var(CASE) {
        assert_endpoint_case(&case);
        return;
    }
    let root = std::env::temp_dir().join(format!("slopctl-endpoint-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(root.join("sidecar/endpoints")).unwrap();
    std::fs::create_dir_all(root.join("endpoints")).unwrap();
    for (path, name) in [
        ("endpoints/local.toml", "native"),
        ("endpoints/tank.toml", "tank"),
        ("sidecar/endpoints/local.toml", "sidecar"),
    ] {
        std::fs::write(
            root.join(path),
            format!("url = 'http://{name}'\ntoken = '{name}-token'\n"),
        )
        .unwrap();
    }
    // An unterminated string makes the TOML error quote the token line.
    std::fs::write(
        root.join("invalid.toml"),
        "url = 'http://x'\ntoken = 'leaked-secret\n",
    )
    .unwrap();
    let outcomes = [
        "paired",
        "unpaired",
        "native",
        "sidecar",
        "explicit",
        "named",
        "missing",
        "invalid",
        "selected",
        "sidecar-url",
    ]
    .map(|case| {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "http::tests::endpoint_credentials_follow_overrides_and_report_descriptor_failures",
                "--nocapture",
            ])
            .env(CASE, case)
            .env("SLOPD_CONFIG_ROOT", &root)
            .env_remove("SLOPD_URL")
            .env_remove("SLOPD_TOKEN")
            .env_remove("SLOPD_ENDPOINT");
        match case {
            "named" => {
                command.env("SLOPD_ENDPOINT", root.join("missing.toml"));
                command.env("SLOPD_URL", "http://ignored");
                // An explicit selection does not inherit environment credentials.
            }
            "paired" | "unpaired" | "sidecar-url" => {
                command.env("SLOPD_URL", "http://override");
                if case != "unpaired" {
                    command.env("SLOPD_TOKEN", "override-token");
                }
            }
            "explicit" => {
                command.env("SLOPD_ENDPOINT", root.join("endpoints/local.toml"));
            }
            "missing" | "invalid" => {
                command.env("SLOPD_ENDPOINT", root.join(format!("{case}.toml")));
            }
            _ => {}
        }
        (case, command.output())
    });
    std::fs::remove_dir_all(root).unwrap();
    for (case, output) in outcomes {
        let output = output.unwrap();
        assert!(
            output.status.success(),
            "{case}: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

fn assert_endpoint_case(case: &str) {
    match case {
        "paired" => {
            let endpoint = load_endpoint(Mode::Native, None).unwrap();
            assert_eq!(endpoint.url, "http://override");
            assert_eq!(endpoint.token, "override-token");
            assert!(endpoint.reload().is_none());
        }
        "unpaired" => {
            let error = load_endpoint(Mode::Native, None).err().unwrap();
            assert!(error.contains("SLOPD_TOKEN is missing"), "{error}");
        }
        "native" | "sidecar" => {
            let mode = if case == "native" {
                Mode::Native
            } else {
                Mode::Sidecar
            };
            let endpoint = load_endpoint(mode, None).unwrap();
            assert_eq!(endpoint.url, format!("http://{case}"));
            assert_eq!(endpoint.token, format!("{case}-token"));
            let reloaded = endpoint.reload().unwrap().unwrap();
            assert_eq!(reloaded.token, endpoint.token);
        }
        "selected" => {
            let config = std::env::var_os("SLOPD_CONFIG_ROOT").unwrap();
            std::fs::write(
                std::path::PathBuf::from(config).join("client.toml"),
                "endpoint = 'tank'\n",
            )
            .unwrap();
            let endpoint = load_endpoint(Mode::Native, None).unwrap();
            assert_eq!(endpoint.url, "http://native");
            assert_eq!(endpoint.token, "native-token");
        }
        "named" => {
            let endpoint = load_endpoint(Mode::Native, Some("tank")).unwrap();
            assert_eq!(endpoint.url, "http://tank");
            assert_eq!(endpoint.token, "tank-token");
        }
        "sidecar-url" => {
            // Credentials would otherwise replace the sidecar selection without a word.
            let error = load_endpoint(Mode::Sidecar, None).err().unwrap();
            assert!(
                error.contains("--sidecar") && error.contains("SLOPD_URL"),
                "{error}"
            );
            let named = load_endpoint(Mode::Sidecar, Some("local")).unwrap();
            assert_eq!(named.url, "http://sidecar");
        }
        "explicit" => {
            // SLOPD_ENDPOINT is how a moved sidecar descriptor is found.
            let endpoint = load_endpoint(Mode::Sidecar, None).unwrap();
            assert_eq!(endpoint.url, "http://native");
            assert_eq!(endpoint.token, "native-token");
        }
        "missing" | "invalid" => {
            let error = load_endpoint(Mode::Native, None).err().unwrap();
            let verb = if case == "missing" {
                "reading"
            } else {
                "parsing"
            };
            assert!(error.starts_with(verb), "{error}");
            assert!(error.contains(&format!("{case}.toml")), "{error}");
            assert!(!error.contains("leaked-secret"), "{error}");
        }
        _ => panic!("unknown endpoint fixture"),
    }
}

#[test]
fn malformed_wire_and_truncated_bodies_report_response_errors() {
    for (status, expected) in [
        ("200 OK", "response 200"),
        ("403 Forbidden", "refused: 403"),
    ] {
        let (endpoint, server) = serve_raw(status, http_wire::CONTENT_TYPE, &[0x80]);
        let error = request(&endpoint, "host", "GET", "/api/health", None).unwrap_err();
        server.join().unwrap().unwrap();
        assert!(error.starts_with(expected), "{error}");
    }
    let (endpoint, server) = serve_truncated();
    let error = request(&endpoint, "host", "GET", "/api/health", None).unwrap_err();
    server.join().unwrap().unwrap();
    assert!(error.starts_with("response:"), "{error}");
}

#[test]
fn response_limit_accepts_the_boundary_and_rejects_one_more_byte() {
    for (size, oversized) in [(32 * 1024 * 1024, false), (32 * 1024 * 1024 + 1, true)] {
        // Zero is an invalid Protobuf tag: at the boundary decoding must still
        // run, while the extra byte must be rejected before decoding.
        let (endpoint, server) = serve_raw("200 OK", http_wire::CONTENT_TYPE, &vec![0; size]);
        let error = request(&endpoint, "host", "GET", "/api/health", None).unwrap_err();
        server.join().unwrap().unwrap();
        if oversized {
            assert_eq!(error, "response exceeds limit");
        } else {
            assert!(error.starts_with("response 200"), "{error}");
        }
    }
}

#[test]
fn unsupported_requests_and_invalid_payloads_fail_before_connecting() {
    let endpoint = Endpoint {
        url: "http://127.0.0.1:0".into(),
        token: "unused".into(),
        source: None,
    };
    for (method, body) in [
        ("PATCH", None),
        ("POST", None),
        ("PUT", None),
        ("GET", Some(json!({}))),
        ("DELETE", Some(json!({}))),
    ] {
        assert_eq!(
            request(&endpoint, "host", method, "/api/tasks", body).unwrap_err(),
            format!("unsupported request: {method}")
        );
    }
    let error = request(
        &endpoint,
        "host",
        "POST",
        "/api/tasks",
        Some(json!({"unknown_field": true})),
    )
    .unwrap_err();
    assert!(!error.starts_with("request:"), "{error}");
}

#[test]
fn prefixed_endpoint_keeps_the_protocol_route_for_decoding() {
    let (mut endpoint, server) = serve_raw("200 OK", http_wire::CONTENT_TYPE, &[]);
    endpoint.url.push_str("/slopd-demo/");
    request(&endpoint, "host", "GET", "/api/health", None).unwrap();
    assert!(
        server
            .join()
            .unwrap()
            .unwrap()
            .starts_with("GET /slopd-demo/api/health HTTP/1.1\r\n")
    );
}

#[test]
fn status_counts_only_open_tasks_in_each_direction_and_omits_credentials() {
    // The daemon narrows each direction by identity, so stale labels do not matter.
    let received = json!({"tasks": [
        {"from":"peer", "to":"old-host", "status":"pending"},
        {"from":"host", "to":"host", "status":"working"},
        {"from":"peer", "to":"host", "status":"done"}
    ]});
    let sent = json!({"tasks": [
        {"from":"old-host", "to":"peer", "status":"accepted"},
        {"from":"host", "to":"host", "status":"working"},
        {"from":"host", "to":"peer", "status":"failed"},
        {"from":"host", "to":"peer", "status":"canceled"}
    ]});
    let (mut endpoint, server) = serve_sequence(vec![
        (
            "200 OK",
            json!({"ok":true,"version":"test-version"}).to_string(),
        ),
        ("200 OK", received.to_string()),
        ("200 OK", sent.to_string()),
    ]);
    endpoint.url.push('/');
    let value = status_value(&endpoint, "host", StatusScope::Full);
    let requests = server.join().unwrap().unwrap();
    assert_eq!(
        value,
        json!({
            "session":"host", "endpoint":endpoint.url, "daemon":"ok",
            "version":"test-version", "waiting":2, "sent":2
        })
    );
    assert!(requests.starts_with("GET /api/health HTTP/1.1\r\n"));
    assert!(requests.contains("GET /api/tasks?direction=received HTTP/1.1\r\n"));
    assert!(requests.contains("GET /api/tasks?direction=sent HTTP/1.1\r\n"));
    assert_eq!(
        requests
            .to_ascii_lowercase()
            .matches("x-slop-token: secret\r\n")
            .count(),
        3
    );
    assert_eq!(
        requests
            .to_ascii_lowercase()
            .matches("x-slop-session: host\r\n")
            .count(),
        3
    );
}

#[test]
fn status_keeps_health_when_tasks_fail_and_stops_when_health_fails() {
    let (endpoint, server) = serve_sequence(vec![
        (
            "200 OK",
            json!({"ok":true,"version":"test-version"}).to_string(),
        ),
        ("403 Forbidden", json!({"error":"tasks denied"}).to_string()),
    ]);
    let value = status_value(&endpoint, "host", StatusScope::Full);
    server.join().unwrap().unwrap();
    assert_eq!(value["daemon"], "ok");
    assert_eq!(value["version"], "test-version");
    assert_eq!(value["error"], "tasks denied");
    assert!(value.get("waiting").is_none());
    assert!(value.get("sent").is_none());

    let (endpoint, server) = serve("503 Service Unavailable", r#"{"error":"maintenance"}"#);
    let value = status_value(&endpoint, "host", StatusScope::Full);
    let requests = server.join().unwrap().unwrap();
    assert_eq!(value["daemon"], "unreachable");
    assert_eq!(value["error"], "maintenance");
    assert!(value.get("version").is_none());
    assert!(!requests.contains("/api/tasks"));
}

#[test]
fn status_reports_transport_failure_without_exposing_the_token() {
    let endpoint = Endpoint {
        url: "not-an-http-url".into(),
        token: "private-token".into(),
        source: None,
    };
    let value = status_value(&endpoint, "host", StatusScope::Full);
    assert_eq!(value["daemon"], "unreachable");
    assert!(value["error"].as_str().unwrap().starts_with("request:"));
    assert!(!value.to_string().contains("private-token"));
    assert!(value.get("waiting").is_none());
}

#[test]
fn health_status_asks_only_for_health() {
    let (endpoint, server) = serve(
        "200 OK",
        &json!({"ok":true,"version":"test-version"}).to_string(),
    );
    let value = status_value(&endpoint, "host", StatusScope::Health);
    let requests = server.join().unwrap().unwrap();
    assert!(daemon_answered(&value));
    assert_eq!(value["version"], "test-version");
    assert!(value.get("waiting").is_none());
    assert!(!requests.contains("/api/tasks"));
}

#[test]
fn health_status_gives_up_on_a_silent_daemon_within_the_healthcheck_timeout() {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (answered, held) = std::sync::mpsc::channel();
    let holder = std::thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        held.recv_timeout(Duration::from_secs(60)).unwrap();
        drop(socket);
    });
    let endpoint = Endpoint {
        url,
        token: "secret".into(),
        source: None,
    };
    let started = std::time::Instant::now();
    let value = status_value(&endpoint, "host", StatusScope::Health);
    // The socket stays open for a minute: only the probe's own limits can end it sooner.
    assert!(started.elapsed() < Duration::from_secs(20), "{value}");
    // Docker's healthcheck kills the probe at three seconds, and the local connect is instant.
    assert!(HEALTH_TIMEOUTS.read < Duration::from_secs(3));
    assert!(!daemon_answered(&value), "{value}");
    answered.send(()).unwrap();
    holder.join().unwrap();
}

#[test]
fn silent_servers_time_out_as_unavailable_instead_of_hanging() {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (answered, held) = std::sync::mpsc::channel();
    let holder = std::thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        held.recv_timeout(Duration::from_secs(60)).unwrap();
        drop(socket);
    });
    let endpoint = Endpoint {
        url,
        token: "secret".into(),
        source: None,
    };
    let bound = Timeouts {
        connect: Duration::from_secs(1),
        read: Duration::from_millis(300),
        write: Duration::from_millis(300),
    };
    let started = std::time::Instant::now();
    let error = send(&endpoint, "host", "GET", "/api/health", None, bound).unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(20), "{error:?}");
    assert_eq!(error.kind, FailureKind::Unavailable, "{error:?}");
    answered.send(()).unwrap();
    holder.join().unwrap();
}

#[test]
fn failures_are_classified_for_retrying_waits() {
    for (status, content_type, body, kind) in [
        (
            "401 Unauthorized",
            None,
            r#"{"error":"bad token"}"#,
            FailureKind::Unauthorized,
        ),
        (
            "404 Not Found",
            None,
            r#"{"error":"missing"}"#,
            FailureKind::Refused(404),
        ),
        (
            "500 Internal Server Error",
            None,
            r#"{"error":"disk"}"#,
            FailureKind::Unavailable,
        ),
        (
            "502 Bad Gateway",
            Some("text/html"),
            "<html>",
            FailureKind::Unavailable,
        ),
        (
            "404 Not Found",
            Some("text/plain"),
            "proxy",
            FailureKind::Invalid,
        ),
    ] {
        let (endpoint, server) = match content_type {
            None => serve(status, body),
            Some(content_type) => serve_raw(status, content_type, body.as_bytes()),
        };
        let error = send(&endpoint, "host", "GET", "/api/health", None, TIMEOUTS).unwrap_err();
        server.join().unwrap().unwrap();
        assert_eq!(error.kind, kind, "{status}: {error:?}");
    }
}
