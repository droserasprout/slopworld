//! Usage catalog, effective row policy, and client row resolution.
//! Provider polling applies this policy; provider adapters supply normalized windows.

use super::{
    CLAUDE_SESSION, CLAUDE_SPEND, CLAUDE_WEEK, CatalogEntry, OPENAI_SESSION, OPENAI_WEEK, Snapshot,
    Unit, UsageRow, Window,
};
use std::collections::HashMap;

pub fn catalog() -> Vec<CatalogEntry> {
    [
        (CLAUDE_SESSION, "Claude session", "anthropic", Unit::Pct, 0),
        (CLAUDE_WEEK, "Claude weekly", "anthropic", Unit::Pct, 1),
        (OPENAI_SESSION, "OpenAI session", "openai", Unit::Pct, 2),
        (OPENAI_WEEK, "OpenAI weekly", "openai", Unit::Pct, 3),
        (
            CLAUDE_SPEND,
            "Claude extra usage",
            "anthropic",
            Unit::Pct,
            5,
        ),
    ]
    .into_iter()
    .map(|(key, label, provider, unit, rank)| CatalogEntry {
        key: key.into(),
        label: label.into(),
        provider: provider.into(),
        unit,
        rank,
        default_poll: false,
    })
    .collect()
}

/// The provider a window key belongs to, whichever account it was read for.
pub(super) fn source_for_key(key: &str) -> Option<&'static str> {
    let key = super::accounts::base(key);
    if key.starts_with("claude_") {
        Some("anthropic")
    } else if key.starts_with("openai_") {
        Some("openai")
    } else {
        None
    }
}

/// The source (provider and account) a window key was read for: `anthropic~work`.
pub(super) fn account_source(key: &str) -> Option<String> {
    source_for_key(key).map(|provider| format!("{provider}{}", super::accounts::suffix(key)))
}

/// Polling settings are per window kind and apply to every account.
pub(super) fn item_enabled(d: &crate::config::Daemon, source: &str, key: &str) -> bool {
    if source_for_key(key) != Some(super::accounts::base(source)) {
        return false;
    }
    d.usage_items
        .get(super::accounts::base(key))
        .map(|item| item.poll)
        .unwrap_or(false)
}

/// Providers poll only when at least one of their rows is explicitly enabled.
pub(super) fn provider_enabled(d: &crate::config::Daemon, source: &str) -> bool {
    d.usage_items
        .iter()
        .any(|(key, item)| source_for_key(key) == Some(super::accounts::base(source)) && item.poll)
}

pub(super) fn resolved_catalog(windows: &[Window]) -> Vec<CatalogEntry> {
    let mut entries = catalog();
    for window in windows {
        if entries.iter().any(|entry| entry.key == window.key) {
            continue;
        }
        let provider = source_for_key(&window.key).unwrap_or("unknown");
        let rank = entries.iter().map(|entry| entry.rank).max().unwrap_or(0) + 1;
        entries.push(CatalogEntry {
            key: window.key.clone(),
            label: window.label.clone(),
            provider: provider.into(),
            unit: window.unit,
            rank,
            default_poll: false,
        });
    }
    rank_accounts(&mut entries);
    entries.sort_by_key(|entry| entry.rank);
    entries
}

/// Ranks each further account's rows after the first account's, in the same order. Accounts
/// follow the order of `entries`, so one account's catalog cannot rank them: the merged one
/// must be ranked again.
pub(super) fn rank_accounts(entries: &mut [CatalogEntry]) {
    const BLOCK: i32 = 1000;
    let base_ranks: HashMap<String, i32> = entries
        .iter()
        .filter(|entry| super::accounts::suffix(&entry.key).is_empty())
        .map(|entry| (entry.key.clone(), entry.rank))
        .collect();
    let mut accounts: Vec<String> = Vec::new();
    for entry in entries {
        let suffix = super::accounts::suffix(&entry.key);
        if suffix.is_empty() {
            continue;
        }
        // Two providers' accounts can share a suffix, a profile's name.
        let source = account_source(&entry.key).unwrap_or_else(|| suffix.to_owned());
        let account = accounts
            .iter()
            .position(|known| *known == source)
            .unwrap_or_else(|| {
                accounts.push(source);
                accounts.len() - 1
            });
        // A window the first account lacks keeps its place within its own account.
        let rank = base_ranks
            .get(super::accounts::base(&entry.key))
            .copied()
            .unwrap_or(entry.rank % BLOCK);
        entry.rank = rank + BLOCK * i32::try_from(account + 1).unwrap_or(i32::MAX / BLOCK - 1);
    }
}

pub(super) fn resolve_rows(snapshot: &Snapshot, d: &crate::config::Daemon) -> Vec<UsageRow> {
    let mut rows = Vec::new();
    for entry in &snapshot.catalog {
        let poll = item_enabled(d, &entry.provider, &entry.key);
        let window = snapshot
            .windows
            .iter()
            .find(|window| window.key == entry.key)
            .cloned();
        // A successful provider response is also an applicability answer: if it returned one
        // of its windows, an omitted catalog entry is not a pending value. In particular, the
        // OpenAI free plan reports its weekly window in `primary_window` and does not have a
        // session window. Keep placeholders only while that provider has supplied no usable
        // windows at all (usually because its first poll failed).
        let source = account_source(&entry.key).unwrap_or_else(|| entry.provider.clone());
        if window.is_none()
            && snapshot
                .windows
                .iter()
                .any(|window| account_source(&window.key).as_deref() == Some(source.as_str()))
        {
            continue;
        }
        let stale = snapshot.failed_sources.contains(&source);
        rows.push(UsageRow {
            key: entry.key.clone(),
            label: window
                .as_ref()
                .map(|window| window.label.clone())
                .unwrap_or_else(|| entry.label.clone()),
            provider: entry.provider.clone(),
            source,
            unit: window
                .as_ref()
                .map(|window| window.unit)
                .unwrap_or(entry.unit),
            rank: entry.rank,
            poll,
            stale,
            window,
        });
    }
    rows.sort_by_key(|row| row.rank);
    rows
}

#[cfg(test)]
#[path = "rows_tests.rs"]
mod tests;
