use super::*;
use crate::tests::http_fixture::{serve, serve_sequence};

fn daemon_report(levels: &[&str]) -> String {
    let checks: Vec<Value> = levels
        .iter()
        .enumerate()
        .map(|(n, level)| {
            let fix = if *level == doctor_level::OK {
                ""
            } else {
                "do this"
            };
            check(&format!("check{n}"), level, format!("summary {n}"), fix)
        })
        .collect();
    json!({ "checks": checks }).to_string()
}

fn health() -> String {
    json!({"ok": true, "version": env!("SLOPWORLD_VERSION")}).to_string()
}

#[test]
fn the_report_fails_only_on_a_failed_check() {
    for (levels, expected) in [
        (vec![doctor_level::OK, doctor_level::WARN], Ok(())),
        (
            vec![doctor_level::FAIL, doctor_level::OK],
            Err("1 check failed".to_string()),
        ),
        (
            vec![doctor_level::FAIL, doctor_level::FAIL],
            Err("2 checks failed".to_string()),
        ),
    ] {
        for json in [false, true] {
            let (endpoint, server) = serve_sequence(vec![
                ("200 OK", health()),
                ("200 OK", daemon_report(&levels)),
            ]);
            let result = run_doctor(&endpoint, "host", json);
            let requests = server.join().unwrap().unwrap();
            assert!(
                requests.contains("GET /api/health HTTP/1.1\r\n"),
                "{requests}"
            );
            assert!(
                requests.contains("GET /api/doctor HTTP/1.1\r\n"),
                "{requests}"
            );
            assert_eq!(result, expected, "{levels:?}");
        }
    }
}

#[test]
fn an_unreachable_daemon_is_one_failed_check() {
    let (endpoint, server) = serve("503 Service Unavailable", r#"{"error":"starting"}"#);
    let checks = collect(&endpoint, "host");
    server.join().unwrap().unwrap();
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0]["id"], "daemon");
    assert_eq!(checks[0]["level"], doctor_level::FAIL);
    assert!(checks[0]["fix"].as_str().unwrap().contains("slopd"));
}

#[test]
fn a_refused_report_keeps_the_client_checks_and_fails() {
    let (endpoint, server) = serve_sequence(vec![
        ("200 OK", health()),
        (
            "403 Forbidden",
            json!({"error": "Only the root token or an agent with SlopWorld control can access this route."}).to_string(),
        ),
    ]);
    let checks = collect(&endpoint, "agent");
    server.join().unwrap().unwrap();
    let ids: Vec<&str> = checks.iter().filter_map(|c| c["id"].as_str()).collect();
    assert_eq!(ids, ["daemon", "version", "doctor"]);
    assert_eq!(failures(&checks), 1);
    assert!(
        checks[2]["summary"]
            .as_str()
            .unwrap()
            .contains("root token")
    );
}

#[test]
fn a_version_mismatch_warns_to_restart() {
    assert_eq!(version_check("0.3.0", "0.3.0")["level"], doctor_level::OK);
    let stale = version_check("0.3.1", "0.3.0");
    assert_eq!(stale["level"], doctor_level::WARN);
    assert!(stale["fix"].as_str().unwrap().contains("restart"));
    assert!(
        version_check("0.3.1", "")["summary"]
            .as_str()
            .unwrap()
            .contains("unknown")
    );
}

#[test]
fn lines_align_and_fixes_sit_under_their_check() {
    let checks = vec![
        check("tmux", doctor_level::OK, "tmux 3.7", ""),
        check(
            "sandbox.bwrap",
            doctor_level::FAIL,
            "bwrap is missing",
            "Install it",
        ),
        check(
            "linger",
            doctor_level::WARN,
            "lingering is off",
            "enable it",
        ),
    ];
    assert_eq!(
        render(&checks),
        "ok    tmux           tmux 3.7\n\
         fail  sandbox.bwrap  bwrap is missing\n\
         \x20                    fix: Install it\n\
         warn  linger         lingering is off\n\
         \x20                    fix: enable it\n\
         \n1 ok, 1 warn, 1 fail\n"
    );
}
