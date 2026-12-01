//! One-time upgrade of app selections stored before command variants existed.
//! Before variants, the built-in `codex` and `claude` apps launched tuned commands.
//! Those commands now live in `app/recommended`, and a bare app name means vanilla.
//! Storage owners call these helpers on raw documents; a schema marker written with
//! the next save keeps an explicit vanilla choice from being upgraded again.

use crate::presets::{RECOMMENDED_VARIANT, VARIANT_SEPARATOR};

/// Storage-only key recording the selection semantics of a document.
pub(crate) const SCHEMA_KEY: &str = "preset_schema";
/// Bare app names select the vanilla root command.
pub(crate) const CURRENT: i64 = 2;

/// Apps whose root command carried SlopWorld tuning before variants existed.
const TUNED_APPS: &[&str] = &["codex", "claude"];

/// Map a legacy bare app selection to the variant carrying its former command line.
fn upgrade_selection(name: &str) -> Option<String> {
    let name = name.trim();
    TUNED_APPS
        .contains(&name)
        .then(|| format!("{name}{VARIANT_SEPARATOR}{RECOMMENDED_VARIANT}"))
}

fn is_legacy(table: &toml::Table) -> bool {
    table
        .get(SCHEMA_KEY)
        .and_then(toml::Value::as_integer)
        .is_none_or(|schema| schema < CURRENT)
}

fn upgrade_field(table: &mut toml::Table, field: &str) {
    let upgraded = table
        .get(field)
        .and_then(toml::Value::as_str)
        .and_then(upgrade_selection);
    if let Some(upgraded) = upgraded {
        table.insert(field.into(), upgraded.into());
    }
}

/// Upgrade one agent record before decoding. A captured command snapshot already
/// pins its command line, so only live catalog selections change meaning.
pub(crate) fn upgrade_agent_record(raw: &mut toml::Value) {
    let Some(table) = raw.as_table_mut() else {
        return;
    };
    if is_legacy(table) && !table.contains_key("command_snapshot") {
        upgrade_field(table, "command");
    }
}

/// Stamp a record being written; its selection already uses current semantics.
pub(crate) fn stamp(document: &mut toml::Value) {
    if let Some(table) = document.as_table_mut() {
        table.insert(SCHEMA_KEY.into(), CURRENT.into());
    }
}

/// Upgrade the settings document's default agent and stamp `[defaults]`.
/// Patch callers run this before applying the client's patch, so a vanilla
/// choice made in the patch is kept as written.
pub(crate) fn upgrade_settings(document: &mut toml::Value) {
    // An omitted section decodes to compiled defaults, which already use variants.
    let Some(defaults) = document
        .get_mut("defaults")
        .and_then(toml::Value::as_table_mut)
    else {
        return;
    };
    if is_legacy(defaults) {
        upgrade_field(defaults, "agent");
        defaults.insert(SCHEMA_KEY.into(), CURRENT.into());
    }
}

#[cfg(test)]
#[path = "variant_migration_tests.rs"]
mod tests;
