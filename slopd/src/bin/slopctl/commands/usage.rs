//! Account quota for every caller (SW-235): the daemon's retained usage snapshot, read-only.
//! The read never wakes polling, so each reading carries its age.

use super::super::format::print_json;
use super::super::http::{Endpoint, request};
use crate::shared::protocol::routes;
use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) fn run(endpoint: &Endpoint, session: &str, json: bool) -> Result<(), String> {
    let mut v = request(endpoint, session, "GET", routes::USAGE, None)?;
    with_reset_times(&mut v);
    if json {
        print_json(&v);
    } else {
        for line in render(&v, now_ms()) {
            outln!("{line}");
        }
    }
    Ok(())
}

fn now_ms() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
    )
    .unwrap_or(u64::MAX)
}

/// `resets_in` counts from its source's fetch, not from now: add the absolute reset time
/// (`resets_at_ms`) to each row's window so a script need not join the per-source map.
fn with_reset_times(v: &mut Value) {
    let fetched = v["source_fetched_ms"].clone();
    let Some(rows) = v.get_mut("rows").and_then(Value::as_array_mut) else {
        return;
    };
    for row in rows {
        let source = row["source"].as_str().unwrap_or_default().to_owned();
        let Some(at) = fetched
            .get(&source)
            .and_then(Value::as_u64)
            .filter(|at| *at > 0)
        else {
            continue;
        };
        let Some(window) = row.get_mut("window").filter(|w| w.is_object()) else {
            continue;
        };
        if let Some(resets_in) = window["resets_in"].as_u64() {
            window["resets_at_ms"] = Value::from(at.saturating_add(resets_in.saturating_mul(1000)));
        }
    }
}

/// One block per account source in the daemon's row order: the source with the reading's age
/// and poll state, then each polled row.
pub(crate) fn render(v: &Value, now: u64) -> Vec<String> {
    let empty = Vec::new();
    let rows: Vec<&Value> = v["rows"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter(|row| row["poll"].as_bool().unwrap_or(false))
        .collect();
    if rows.is_empty() {
        return vec![
            "no usage rows: no provider login, or polling is off for every window (Settings > Integrations > Usage)".into(),
        ];
    }
    let failed: Vec<&str> = v["failed_sources"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let mut sources: Vec<&str> = Vec::new();
    for row in &rows {
        let source = row["source"].as_str().unwrap_or("?");
        if !sources.contains(&source) {
            sources.push(source);
        }
    }
    let width = rows
        .iter()
        .map(|row| row["label"].as_str().unwrap_or("?").chars().count())
        .max()
        .unwrap_or(0);
    let mut out = Vec::new();
    for source in sources {
        let fetched = v["source_fetched_ms"]
            .get(source)
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let mut head = source.to_owned();
        if fetched == 0 {
            head.push_str("  no reading yet");
        } else {
            head.push_str(&format!("  read {}", ago(fetched, now)));
        }
        if failed.contains(&source) {
            head.push_str("  last poll failed");
            // The snapshot keeps one error; it names this source only when no other failed.
            if let Some(error) = v["error"]
                .as_str()
                .filter(|e| !e.is_empty() && failed.len() == 1)
            {
                head.push_str(&format!(": {error}"));
            }
        }
        out.push(head);
        for row in rows
            .iter()
            .filter(|row| row["source"].as_str() == Some(source))
        {
            let label = row["label"].as_str().unwrap_or("?");
            let window = &row["window"];
            let mut line = format!("  {label:<width$}  ");
            if window.is_object() {
                line.push_str(&amount(window));
                if let Some(resets_in) = window["resets_in"].as_u64().filter(|_| fetched > 0) {
                    let at = fetched.saturating_add(resets_in.saturating_mul(1000));
                    if at > now {
                        line.push_str(&format!("  resets in {}", span((at - now) / 1000)));
                    } else {
                        line.push_str("  reset since this reading");
                    }
                }
            } else {
                line.push_str("no value");
            }
            out.push(line.trim_end().to_owned());
        }
    }
    let oldest = v["source_fetched_ms"].as_object().and_then(|map| {
        map.values()
            .filter_map(Value::as_u64)
            .filter(|ms| *ms > 0)
            .min()
    });
    if oldest.is_none_or(|ms| now.saturating_sub(ms) > STALE_AFTER_MS) {
        out.push(
            "note: the daemon polls usage only while a SlopWorld client is connected; this reading may be out of date".into(),
        );
    }
    out
}

/// Past this age a reading is called out: polling runs every few minutes while a client is open.
const STALE_AFTER_MS: u64 = 15 * 60 * 1000;

fn amount(window: &Value) -> String {
    let pct = window["pct"].as_f64().unwrap_or(0.0);
    if window["unit"].as_str() == Some("usd")
        && let Some(spent) = window["amount"].as_f64()
    {
        return match window["limit"].as_f64() {
            Some(limit) => format!("${spent:.2} of ${limit:.2} ({pct:.0}%)"),
            None => format!("${spent:.2}"),
        };
    }
    format!("{pct:>3.0}% used")
}

fn ago(ms: u64, now: u64) -> String {
    format!("{} ago", span(now.saturating_sub(ms) / 1000))
}

/// A duration in its two largest units: `45s`, `12m`, `2h 5m`, `3d 4h`.
fn span(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 => format!("{}m", secs / 60),
        3600..=86399 => format!("{}h {}m", secs / 3600, secs % 3600 / 60),
        _ => format!("{}d {}h", secs / 86400, secs % 86400 / 3600),
    }
}

#[cfg(test)]
#[path = "usage_tests.rs"]
mod tests;
