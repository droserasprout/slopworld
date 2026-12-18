use super::*;
use serde_json::json;

const NOW: u64 = 1_800_000_000_000;

fn snapshot() -> Value {
    json!({
        "ok": false,
        "error": "usage endpoint returned 500",
        "failed_sources": ["openai"],
        "source_fetched_ms": {"anthropic": NOW - 120_000, "openai": NOW - 30_000},
        "rows": [
            {"key": "claude_session", "label": "Session", "source": "anthropic", "poll": true,
             "window": {"pct": 34.0, "unit": "pct", "resets_in": 7_500}},
            {"key": "claude_spend", "label": "Extra usage", "source": "anthropic", "poll": true,
             "window": {"pct": 6.4, "unit": "usd", "amount": 3.2, "limit": 50.0}},
            {"key": "claude_week", "label": "Week", "source": "anthropic", "poll": false,
             "window": {"pct": 12.0, "unit": "pct"}},
            {"key": "openai_week", "label": "Week", "source": "openai", "poll": true,
             "window": {"pct": 5.0, "unit": "pct", "resets_in": 10}},
            {"key": "openai_session", "label": "Session", "source": "openai", "poll": true},
        ],
    })
}

#[test]
fn renders_each_source_with_age_failures_and_reset_countdowns_from_its_own_fetch() {
    assert_eq!(
        render(&snapshot(), NOW),
        [
            "anthropic  read 2m ago",
            "  Session       34% used  resets in 2h 3m",
            "  Extra usage  $3.20 of $50.00 (6%)",
            "openai  read 30s ago  last poll failed: usage endpoint returned 500",
            "  Week           5% used  reset since this reading",
            "  Session      no value",
        ]
    );
}

#[test]
fn an_old_or_missing_reading_says_polling_needs_a_client_and_no_rows_says_why() {
    let mut old = snapshot();
    old["source_fetched_ms"]["anthropic"] = json!(NOW - 3_600_000);
    assert!(
        render(&old, NOW)
            .last()
            .unwrap()
            .starts_with("note: the daemon polls")
    );
    let lines = render(&json!({"rows": []}), NOW);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].starts_with("no usage rows"));
}

#[test]
fn json_gains_absolute_reset_times_only_where_both_halves_are_known() {
    let mut v = snapshot();
    with_reset_times(&mut v);
    assert_eq!(
        v["rows"][0]["window"]["resets_at_ms"],
        json!(NOW - 120_000 + 7_500_000)
    );
    assert!(v["rows"][1]["window"].get("resets_at_ms").is_none());
    assert!(v["rows"][4].get("window").is_none());
}
