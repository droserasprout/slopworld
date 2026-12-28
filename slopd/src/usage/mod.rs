//! Provider usage model and polling laps; application owns scheduling and publication.
//! Preserve snapshots after failures. Unknown responses supply no values, instead of incorrect zero values.

use std::collections::HashMap;

use serde::Serialize;

mod accounts;
mod anthropic_cache;
mod parsing;
mod polling;
pub(crate) use polling::UsagePollers;
mod providers;
mod publication;
mod rows;
mod schedule;

pub use rows::catalog;
#[cfg(test)]
mod test_http;
#[cfg(test)]
use parsing::{parse, parse_openai};
pub const CLAUDE_SESSION: &str = "claude_session";
pub const CLAUDE_WEEK: &str = "claude_week";
pub const CLAUDE_SPEND: &str = "claude_spend";
pub const OPENAI_SESSION: &str = "openai_session";
pub const OPENAI_WEEK: &str = "openai_week";

/// Include units in the protocol so clients can distinguish percentages from monetary amounts without interpreting keys.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Unit {
    /// Percent of a window spent, which is every rate limit.
    #[default]
    Pct,
    /// Dollars spent, which is only ever the extra-usage budget.
    Usd,
}

crate::wire_enum!(Unit, {
    Unit::Pct => crate::shared::protocol::enums::usage_unit::PCT,
    Unit::Usd => crate::shared::protocol::enums::usage_unit::USD,
});

/// A rate-limit window or extra-usage budget. The `unit` field distinguishes their values.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Window {
    pub key: String,
    pub label: String,
    /// Percentage from 0 to 100. Always present, even when the monetary amount is unavailable.
    pub pct: f32,
    pub unit: Unit,
    /// Monetary amount, if supplied by the response. Otherwise, the row shows only a percentage.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<f32>,
    /// Time until reset. The client uses its own clock to update the countdown between snapshots.
    pub resets_in: Option<u64>,
    /// The window's whole length, when the provider states it: with `resets_in`, where
    /// in the window now is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period_secs: Option<u64>,
}

/// A daemon-owned usage row definition. Clients may choose icons and wording, but never
/// reconstructs provider/default-poll/rank policy from a key prefix.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct CatalogEntry {
    pub key: String,
    pub label: String,
    pub provider: String,
    pub unit: Unit,
    pub rank: i32,
    pub default_poll: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct UsageRow {
    pub key: String,
    pub label: String,
    pub provider: String,
    /// The account source this row was read for (`anthropic~work`), which keys the snapshot's
    /// per-source maps; `provider` alone cannot tell two accounts apart.
    pub source: String,
    pub unit: Unit,
    pub rank: i32,
    pub poll: bool,
    pub stale: bool,
    /// Absent is a real state: the provider is enabled but has not supplied a usable value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<Window>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Snapshot {
    /// Internal provider state. Publication omits sources lacking configured credentials.
    #[serde(skip)]
    pub credentials_missing: bool,
    /// If false, `windows` retains the last successful poll results.
    /// This preserves previous values during network failures.
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// One source's plan, read from its credentials file or its reply, such as "pro" or "max".
    /// Publication keys it by source.
    #[serde(skip)]
    pub plan: String,
    /// The plan of each source that states one: accounts can differ.
    pub source_plan: HashMap<String, String>,
    /// Unix millis of the last successful poll, so the client can age the numbers.
    pub fetched_ms: u64,
    /// Last successful poll per provider, preserved when its values survive a failed poll.
    pub source_fetched_ms: HashMap<String, u64>,
    /// Each enabled provider's current poll interval (seconds). A row is overdue only after
    /// missing a poll at its own cadence; Anthropic, for one, never polls under five minutes.
    pub source_poll_secs: HashMap<String, u64>,
    /// Enabled providers with credentials, including those without responses.
    /// Failed requests keep placeholder icons; missing credentials hide the provider.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
    /// Enabled sources whose last poll failed.
    /// `ok` describes the combined display. This list lets the client dim only providers with outdated data.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub failed_sources: Vec<String>,
    pub windows: Vec<Window>,
    pub catalog: Vec<CatalogEntry>,
    pub rows: Vec<UsageRow>,
}

impl Snapshot {
    fn failed(prev: &Snapshot, why: impl std::fmt::Display) -> Snapshot {
        Snapshot {
            ok: false,
            error: Some(why.to_string()),
            ..prev.clone()
        }
    }

    /// Compare display fields. Fetch time indicates the age of values.
    /// Sources and failures preserve placeholder rows and identify outdated provider data.
    pub fn same_readout(&self, other: &Snapshot) -> bool {
        self.ok == other.ok
            && self.error == other.error
            && self.plan == other.plan
            && self.source_plan == other.source_plan
            && self.failed_sources == other.failed_sources
            && self.source_poll_secs == other.source_poll_secs
            && self.windows == other.windows
            && self.sources == other.sources
            && self.catalog == other.catalog
            && self.rows == other.rows
    }
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            credentials_missing: false,
            ok: false,
            error: None,
            plan: String::new(),
            source_plan: HashMap::new(),
            fetched_ms: 0,
            source_fetched_ms: HashMap::new(),
            source_poll_secs: HashMap::new(),
            sources: Vec::new(),
            failed_sources: Vec::new(),
            windows: Vec::new(),
            catalog: catalog(),
            rows: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests;
