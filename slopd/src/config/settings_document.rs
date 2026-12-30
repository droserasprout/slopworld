//! Root-only document preparation for the record layout. No disk or publication.
//! The manager must validate the assembled candidate and commit before publication.
//!
//! `config.toml` belongs to the user: edits change the parsed `toml_edit` document in place,
//! so comments, key order and formatting survive every save. Errors never quote the file
//! (`shared::secret_toml`), because it holds the root token.

use super::Settings;
use crate::config::{Config, TOKEN_REDACTED};
use crate::shared::secret_toml;
use anyhow::{Context, Result, bail};
use toml_edit::{DocumentMut, Item, TableLike};

pub(crate) struct PreparedSettings {
    pub(crate) candidate: Config,
    pub(crate) text: String,
}

/// Replacement owns settings and extensions, never workspace membership. The
/// caller holds the persistence gate and supplies its accepted workspace view.
/// The text is stored as given, apart from a redacted token: the token of the `current`
/// file takes its place, also a new one that waits there for the next start. The candidate
/// then keeps the accepted token.
pub(crate) fn replace(old: &Config, current: &str, text: &str) -> Result<PreparedSettings> {
    let mut document = parse(text)?;
    reject_workspace(document.as_table().iter().map(|(key, _)| key))?;
    let stored = stored_token(current);
    let hidden = restore_redacted_token(
        stored.as_deref().unwrap_or(&old.daemon.token),
        &mut document,
    );
    let mut candidate = old.clone();
    candidate.settings = decode(&document)?;
    if hidden {
        candidate.daemon.token.clone_from(&old.daemon.token);
    }
    Ok(PreparedSettings {
        candidate,
        text: document.to_string(),
    })
}

/// Apply `patch` to the accepted settings, and to the file on its own: the file may hold
/// edits made since startup, which stay there and wait for the next start.
/// JSON-to-TOML conversion remains at the API boundary. Explicit false, zero,
/// empty strings and arrays are values; only absent keys mean unchanged.
pub(crate) fn patch(old: &Config, text: &str, patch: toml::Value) -> Result<PreparedSettings> {
    let toml::Value::Table(mut patch) = patch else {
        bail!("root settings must be a table");
    };
    reject_workspace(patch.keys().map(String::as_str))?;
    let mut document = parse(text)?;
    reject_workspace(document.as_table().iter().map(|(key, _)| key))?;
    // A redacted token means unchanged, also for a new one that waits in the file.
    drop_redacted_token(&mut patch);

    let mut accepted = toml::Table::try_from(&old.settings)?;
    merge_values(&mut accepted, patch.clone());
    let mut candidate = old.clone();
    candidate.settings = accepted
        .try_into()
        .map_err(|error: toml::de::Error| secret_toml::Error::new(error.message(), None, ""))
        .context("decoding root settings")?;

    restore_redacted_token(&old.daemon.token, &mut document);
    // Startup clamps oversized stored intervals only in memory; persist the clamp too.
    clamp_stored_usage_intervals(&mut document);
    // What the file leaves out has the value it would start with, not the accepted one.
    let waiting = decode(&document);
    let defaults = toml::Value::try_from(waiting.as_ref().unwrap_or(&old.settings))?;
    merge(document.as_table_mut(), patch, defaults.as_table());
    Ok(PreparedSettings {
        candidate,
        text: document.to_string(),
    })
}

fn parse(text: &str) -> Result<DocumentMut> {
    text.parse::<DocumentMut>()
        .map_err(|error| secret_toml::Error::new(error.message(), error.span(), text))
        .context("parsing root settings")
}

fn decode(document: &DocumentMut) -> Result<Settings> {
    secret_toml::from_str(&document.to_string()).context("decoding root settings")
}

/// The token of a file, if it holds a real one. A replacement may repair a file that does
/// not parse, so that is no error here.
fn stored_token(text: &str) -> Option<String> {
    let document = text.parse::<DocumentMut>().ok()?;
    let token = document.get("daemon")?.get("token")?.as_str()?;
    (!token.trim().is_empty() && token != TOKEN_REDACTED).then(|| token.to_owned())
}

/// Put `token` in place of the redaction marker. False when the document has no marker.
fn restore_redacted_token(token: &str, document: &mut DocumentMut) -> bool {
    let Some(marker) = document
        .get_mut("daemon")
        .and_then(Item::as_table_like_mut)
        .and_then(|daemon| daemon.get_mut("token"))
        .filter(|token| token.as_str() == Some(TOKEN_REDACTED))
    else {
        return false;
    };
    replace_value(marker, toml_edit::value(token));
    true
}

fn drop_redacted_token(patch: &mut toml::Table) {
    let Some(toml::Value::Table(daemon)) = patch.get_mut("daemon") else {
        return;
    };
    if daemon.get("token").and_then(toml::Value::as_str) == Some(TOKEN_REDACTED) {
        daemon.remove("token");
        if daemon.is_empty() {
            patch.remove("daemon");
        }
    }
}

/// Merge `patch` into the user's table. A key the document lacks starts from its value in
/// `defaults`: a valid sparse root can omit a whole defaulted section (a map with
/// default entries, say), and a leaf added alone must not drop the rest of that section.
fn merge(base: &mut dyn TableLike, patch: toml::Table, defaults: Option<&toml::Table>) {
    for (key, value) in patch {
        let default = defaults.and_then(|defaults| defaults.get(&key));
        match (base.get_mut(&key), value) {
            (Some(existing), toml::Value::Table(patch)) if existing.is_table_like() => {
                if let Some(existing) = existing.as_table_like_mut() {
                    merge(existing, patch, default.and_then(toml::Value::as_table));
                }
            }
            (Some(existing), value) => replace_value(existing, item(value)),
            (None, toml::Value::Table(patch)) => {
                let mut materialized = match default {
                    Some(toml::Value::Table(default)) => default.clone(),
                    _ => toml::Table::new(),
                };
                merge_values(&mut materialized, patch);
                base.insert(&key, item(toml::Value::Table(materialized)));
            }
            (None, value) => {
                base.insert(&key, item(value));
            }
        }
    }
}

fn merge_values(base: &mut toml::Table, patch: toml::Table) {
    for (key, value) in patch {
        match (base.get_mut(&key), value) {
            (Some(toml::Value::Table(existing)), toml::Value::Table(patch)) => {
                merge_values(existing, patch);
            }
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

/// Swap a value and keep the comments around it. A table replaced by a value, or the
/// reverse, takes the new item whole.
fn replace_value(existing: &mut Item, mut new: Item) {
    if let (Some(old), Some(value)) = (existing.as_value(), new.as_value_mut()) {
        *value.decor_mut() = old.decor().clone();
    }
    *existing = new;
}

/// New tables become standard `[section]` tables; tables inside arrays stay inline.
fn item(value: toml::Value) -> Item {
    match value {
        toml::Value::Table(table) => {
            let mut out = toml_edit::Table::new();
            for (key, value) in table {
                out.insert(&key, item(value));
            }
            Item::Table(out)
        }
        value => Item::Value(edit_value(value)),
    }
}

fn edit_value(value: toml::Value) -> toml_edit::Value {
    match value {
        toml::Value::String(value) => value.into(),
        toml::Value::Integer(value) => value.into(),
        toml::Value::Float(value) => value.into(),
        toml::Value::Boolean(value) => value.into(),
        toml::Value::Datetime(value) => value.into(),
        toml::Value::Array(values) => values
            .into_iter()
            .map(edit_value)
            .collect::<toml_edit::Array>()
            .into(),
        toml::Value::Table(table) => table
            .into_iter()
            .map(|(key, value)| (key, edit_value(value)))
            .collect::<toml_edit::InlineTable>()
            .into(),
    }
}

/// Mirrors `clamp_loaded_usage_intervals` on the stored document, in place.
fn clamp_stored_usage_intervals(document: &mut DocumentMut) {
    let Some(daemon) = document.get_mut("daemon").and_then(Item::as_table_like_mut) else {
        return;
    };
    let max = i64::try_from(crate::config::MAX_USAGE_POLL_SECS).unwrap_or(i64::MAX);
    let clamp = |value: Option<&mut Item>| {
        if let Some(item) = value
            && item.as_integer().is_some_and(|seconds| seconds > max)
        {
            replace_value(item, toml_edit::value(max));
        }
    };
    clamp(daemon.get_mut("usage_poll_secs"));
    if let Some(items) = daemon
        .get_mut("usage_items")
        .and_then(Item::as_table_like_mut)
    {
        for (_, item) in items.iter_mut() {
            clamp(item.get_mut("interval_secs"));
        }
    }
}

fn reject_workspace<'a>(mut keys: impl Iterator<Item = &'a str>) -> Result<()> {
    if let Some(key) =
        keys.find(|key| ["project", "session", "host_terminal", "library"].contains(key))
    {
        bail!("inline {key} is not supported in root settings; use its owning API");
    }
    Ok(())
}
