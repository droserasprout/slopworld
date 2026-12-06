//! App feature validation and flattening into one launch command line.
//! `presets.rs` owns the stored model; catalog admission and `presets/edit.rs`
//! call `validate_features`, and `Table::command` hands out the flattened result.

use std::collections::BTreeSet;

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value};

use super::edit::valid_name;
use super::{CommandFeature, CommandPreset};
use crate::sandbox::shell_quote;

type Settings = Map<String, Value>;

impl CommandFeature {
    fn settings(&self) -> Result<Option<Settings>> {
        let Some(text) = self.settings.as_deref().map(str::trim) else {
            return Ok(None);
        };
        if text.is_empty() {
            return Ok(None);
        }
        let value: Value = serde_json::from_str(text)
            .with_context(|| format!("feature {:?} settings are not JSON", self.name))?;
        match value {
            Value::Object(settings) => Ok(Some(settings)),
            _ => bail!("feature {:?} settings must be a JSON object", self.name),
        }
    }
}

impl CommandPreset {
    /// Reject definitions that could not launch: malformed or duplicate names,
    /// settings without a flag to carry them, and enabled features that disagree.
    /// Disabled features are parsed too, so a toggle can only fail on a conflict.
    pub(crate) fn validate_features(&self) -> Result<()> {
        if let Some(flag) = &self.settings_flag {
            ensure!(
                !flag.trim().is_empty() && !flag.contains(char::is_whitespace),
                "app {:?} settings flag must be one argument",
                self.name
            );
        }
        let mut seen = BTreeSet::new();
        for feature in &self.features {
            valid_name(&feature.name)?;
            ensure!(
                seen.insert(feature.name.as_str()),
                "app {:?} defines feature {:?} twice",
                self.name,
                feature.name
            );
            ensure!(
                feature.settings()?.is_none() || self.settings_flag.is_some(),
                "feature {:?} has settings but app {:?} names no settings flag",
                feature.name,
                self.name
            );
        }
        self.merged_settings().map(drop)
    }

    /// The launch definition: the command line followed by each enabled feature's
    /// arguments in order, then the merged settings once. Features are consumed, so
    /// a captured snapshot pins this command line.
    pub(super) fn flattened(&self) -> Result<Self> {
        let mut cmd = self.cmd.trim().to_string();
        for feature in self.features.iter().filter(|feature| feature.enabled) {
            if let Some(args) = feature.args.as_deref().map(str::trim)
                && !args.is_empty()
            {
                cmd.push(' ');
                cmd.push_str(args);
            }
        }
        if let (Some(flag), Some(settings)) = (&self.settings_flag, self.merged_settings()?) {
            cmd.push(' ');
            cmd.push_str(flag.trim());
            cmd.push(' ');
            cmd.push_str(&shell_quote(&Value::Object(settings).to_string()));
        }
        Ok(Self {
            cmd,
            settings_flag: None,
            features: Vec::new(),
            ..self.clone()
        })
    }

    /// The flattened command line for catalog views; the bare one when features
    /// are invalid, which admission has already ruled out.
    pub(crate) fn launch_cmd(&self) -> String {
        self.flattened()
            .map_or_else(|_| self.cmd.clone(), |flat| flat.cmd)
    }

    fn merged_settings(&self) -> Result<Option<Settings>> {
        let mut merged: Option<(Settings, Owners)> = None;
        for feature in self.features.iter().filter(|feature| feature.enabled) {
            let Some(settings) = feature.settings()? else {
                continue;
            };
            let (target, owners) = merged.get_or_insert_default();
            merge(target, owners, settings, &feature.name, "")?;
        }
        Ok(merged.map(|(settings, _)| settings))
    }
}

/// Which feature first set each scalar path, for naming both sides of a conflict.
type Owners = std::collections::BTreeMap<String, String>;

/// Objects merge by key and arrays concatenate, so features can each add hooks or
/// environment entries. Any other disagreement has no safe winner and is refused.
fn merge(
    target: &mut Settings,
    owners: &mut Owners,
    source: Settings,
    feature: &str,
    prefix: &str,
) -> Result<()> {
    for (key, value) in source {
        let path = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        match (target.get_mut(&key), value) {
            (None, value) => {
                owners.insert(path, feature.to_string());
                target.insert(key, value);
            }
            (Some(Value::Object(existing)), Value::Object(incoming)) => {
                merge(existing, owners, incoming, feature, &path)?;
            }
            (Some(Value::Array(existing)), Value::Array(incoming)) => existing.extend(incoming),
            (Some(existing), incoming) if *existing == incoming => {}
            (Some(_), _) => {
                // A nested path inherits the owner of the object that introduced it.
                let owner = owners
                    .iter()
                    .filter(|(owned, _)| path == **owned || path.starts_with(&format!("{owned}.")))
                    .max_by_key(|(owned, _)| owned.len())
                    .map_or("another feature", |(_, owner)| owner.as_str());
                bail!("features {owner:?} and {feature:?} set {path:?} differently");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "features_tests.rs"]
mod tests;
