//! `slopctl doctor`: the daemon's host readiness report (`GET /api/doctor`, owned by
//! slopd's `doctor` module) behind this client's own reachability and version checks.
//! Read-only; the exit status is 1 when any check fails, so installers and healthchecks
//! can rely on it.

use super::super::format::print_json;
use super::super::http::{Endpoint, request};
use crate::shared::protocol::{enums::doctor_level, routes};
use serde_json::{Value, json};
use std::fmt::Write;

pub(super) fn run_doctor(endpoint: &Endpoint, session: &str, json: bool) -> Result<(), String> {
    let checks = collect(endpoint, session);
    if json {
        print_json(&json!({ "checks": checks }));
    } else {
        out!("{}", render(&checks));
    }
    match failures(&checks) {
        0 => Ok(()),
        1 => Err("1 check failed".into()),
        n => Err(format!("{n} checks failed")),
    }
}

fn check(id: &str, level: &str, summary: impl Into<String>, fix: impl Into<String>) -> Value {
    json!({"id": id, "level": level, "summary": summary.into(), "fix": fix.into()})
}

/// Client checks first; the daemon's report follows once it answers.
fn collect(endpoint: &Endpoint, session: &str) -> Vec<Value> {
    let url = endpoint.url.trim_end_matches('/');
    let health = match request(endpoint, session, "GET", routes::HEALTH, None) {
        Ok(health) => health,
        Err(error) => {
            return vec![check(
                "daemon",
                doctor_level::FAIL,
                format!("no daemon answers at {url}: {error}"),
                "Start it (systemctl --user start slopd.service, or the sidecar container); slopctl logs shows why it stopped",
            )];
        }
    };
    let mut checks = vec![
        check(
            "daemon",
            doctor_level::OK,
            format!("reachable at {url}"),
            "",
        ),
        version_check(
            env!("SLOPWORLD_VERSION"),
            health.get("version").and_then(Value::as_str).unwrap_or(""),
        ),
    ];
    match request(endpoint, session, "GET", routes::DOCTOR, None) {
        Ok(report) => checks.extend(report.get("checks").and_then(Value::as_array).cloned().unwrap_or_default()),
        Err(error) => checks.push(check(
            "doctor",
            doctor_level::FAIL,
            format!("the daemon did not run its checks: {error}"),
            "Run slopctl doctor with the root token (the host identity) or as an agent with SlopWorld control, against a daemon of the same version",
        )),
    }
    checks
}

/// An upgraded package leaves the running daemon on the old binary until it restarts.
fn version_check(client: &str, daemon: &str) -> Value {
    if client == daemon {
        return check(
            "version",
            doctor_level::OK,
            format!("slopctl and slopd {client}"),
            "",
        );
    }
    check(
        "version",
        doctor_level::WARN,
        format!(
            "slopctl {client}, slopd {}",
            if daemon.is_empty() { "unknown" } else { daemon }
        ),
        "After an upgrade, restart the daemon (systemctl --user restart slopd.service); otherwise update slopctl",
    )
}

fn failures(checks: &[Value]) -> usize {
    checks
        .iter()
        .filter(|check| check.get("level").and_then(Value::as_str) == Some(doctor_level::FAIL))
        .count()
}

/// One line per check, its fix indented below; a tally closes the report.
#[expect(clippy::expect_used, reason = "formatting into a String cannot fail")]
fn render(checks: &[Value]) -> String {
    let text = |check: &Value, key: &str| {
        check
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let width = checks
        .iter()
        .map(|check| text(check, "id").chars().count())
        .max()
        .unwrap_or(0);
    let mut out = String::new();
    for check in checks {
        let level = text(check, "level");
        writeln!(
            out,
            "{level:<4}  {:<width$}  {}",
            text(check, "id"),
            text(check, "summary")
        )
        .expect("writing to a String cannot fail");
        let fix = text(check, "fix");
        if !fix.is_empty() {
            writeln!(out, "{:<4}  {:<width$}  fix: {fix}", "", "")
                .expect("writing to a String cannot fail");
        }
    }
    let count = |level: &str| {
        checks
            .iter()
            .filter(|check| text(check, "level") == level)
            .count()
    };
    let fail = failures(checks);
    writeln!(
        out,
        "\n{} ok, {} warn, {fail} fail",
        count(doctor_level::OK),
        count(doctor_level::WARN)
    )
    .expect("writing to a String cannot fail");
    out
}

#[cfg(test)]
#[path = "doctor_tests.rs"]
mod tests;
