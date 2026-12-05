//! Accepted client preferences and atomic persistence for their shared and device layers.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::{Context, Result};

use super::{Event, EventPublisher};
mod import;
use crate::shared::wire;
pub(crate) use import::{ImportError, ProjectIds};

pub(crate) const DOCUMENT_LIMIT: usize = 256 * 1024;
const DEVICE_LIMIT: usize = 64;

#[derive(Clone, Default, serde::Deserialize, serde::Serialize)]
struct Preferences {
    revision: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    profile_imported: bool,
    shared: serde_json::Map<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    device_defaults: serde_json::Map<String, serde_json::Value>,
    devices: BTreeMap<String, serde_json::Map<String, serde_json::Value>>,
    // Old stores retained sparse device overrides. A written device document is
    // now a full snapshot, so removing an imported key stays removed.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    device_snapshots: BTreeSet<String>,
}

pub(crate) struct Store {
    path: PathBuf,
    accepted: Mutex<Option<Preferences>>,
    events: EventPublisher,
}

#[derive(Debug)]
pub(crate) enum SaveError {
    Invalid,
    Conflict,
    Storage(anyhow::Error),
}

impl Store {
    pub(super) fn new(path: PathBuf, events: EventPublisher) -> Self {
        Self {
            path,
            accepted: Mutex::new(None),
            events,
        }
    }

    fn load(&self) -> Result<Preferences> {
        match std::fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).context("read client preferences"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(Preferences::default())
            }
            Err(error) => Err(error).context("read client preferences"),
        }
    }

    fn with_accepted<T>(
        &self,
        operation: impl FnOnce(&mut Preferences) -> Result<T, SaveError>,
    ) -> Result<T, SaveError> {
        let mut accepted = self.accepted.lock().map_err(|_poisoned| {
            SaveError::Storage(anyhow::anyhow!("client preferences lock poisoned"))
        })?;
        if accepted.is_none() {
            *accepted = Some(self.load().map_err(SaveError::Storage)?);
        }
        let preferences = accepted
            .as_mut()
            .ok_or_else(|| SaveError::Storage(anyhow::anyhow!("client preferences unavailable")))?;
        operation(preferences)
    }

    pub(crate) fn get(&self, device: &str) -> Result<wire::ClientPreferences, SaveError> {
        validate_device(device)?;
        self.with_accepted(|accepted| Ok(accepted.view(device)))
    }

    pub(crate) fn import(
        &self,
        profile_text: Option<&str>,
        projects: &ProjectIds,
    ) -> Result<wire::Ack, ImportError> {
        let (shared, device_defaults) = import::read(profile_text, projects)?;
        self.with_accepted(|accepted| {
            if !accepted.can_import() {
                return Err(SaveError::Conflict);
            }
            let mut next = accepted.clone();
            next.revision = next_revision(accepted.revision)?;
            next.profile_imported = true;
            next.shared = shared;
            next.device_defaults = device_defaults;
            next.device_snapshots.clear();
            if let Some(workspace) = next
                .device_defaults
                .get("workspace")
                .and_then(serde_json::Value::as_object)
            {
                for overlay in next.devices.values_mut() {
                    if let Some(saved) = overlay
                        .get_mut("workspace")
                        .and_then(serde_json::Value::as_object_mut)
                    {
                        saved.extend(workspace.clone());
                    }
                }
            }
            self.commit(accepted, next)?;
            Ok(wire::Ack { ok: true })
        })
        .map_err(ImportError::Save)
    }

    fn commit(&self, accepted: &mut Preferences, next: Preferences) -> Result<(), SaveError> {
        let encoded =
            serde_json::to_string(&next).map_err(|error| SaveError::Storage(error.into()))?;
        crate::paths::write_atomic(&self.path, &encoded, Some(0o600))
            .map_err(SaveError::Storage)?;
        *accepted = next;
        self.events.emit(Event::ClientPreferencesChanged {
            revision: accepted.revision,
        });
        Ok(())
    }

    pub(crate) fn save(
        &self,
        device: &str,
        update: &wire::ClientPreferencesUpdate,
    ) -> Result<wire::ClientPreferences, SaveError> {
        validate_device(device)?;
        let shared = parse_document(update.shared_json.as_deref())?;
        let overlay = parse_document(update.device_json.as_deref())?;
        self.with_accepted(|accepted| {
            if Some(accepted.revision) != update.expected_revision {
                return Err(SaveError::Conflict);
            }

            let mut next = accepted.clone();
            if let Some(shared) = shared {
                next.shared = shared;
            }
            if let Some(overlay) = overlay {
                if overlay.is_empty() && next.device_defaults.is_empty() {
                    next.devices.remove(device);
                    next.device_snapshots.remove(device);
                } else {
                    next.devices.insert(device.to_owned(), overlay);
                    if !next.device_defaults.is_empty() {
                        next.device_snapshots.insert(device.to_owned());
                    }
                }
            }
            if next.devices.len() > DEVICE_LIMIT {
                return Err(SaveError::Invalid);
            }
            if next.shared == accepted.shared
                && next.devices == accepted.devices
                && next.device_snapshots == accepted.device_snapshots
            {
                return Ok(accepted.view(device));
            }
            next.revision = next_revision(accepted.revision)?;
            self.commit(accepted, next)?;
            Ok(accepted.view(device))
        })
    }
}

fn next_revision(revision: u64) -> Result<u64, SaveError> {
    revision
        .checked_add(1)
        .ok_or_else(|| SaveError::Storage(anyhow::anyhow!("client preference revisions exhausted")))
}

impl Preferences {
    fn can_import(&self) -> bool {
        // Opening Settings records device workspace focus before the user can choose Import.
        !self.profile_imported
            && self.shared.is_empty()
            && self.device_defaults.is_empty()
            && self
                .devices
                .values()
                .all(|device| device.keys().all(|key| key == "workspace"))
    }

    fn view(&self, device: &str) -> wire::ClientPreferences {
        let mut overlay = if self.device_snapshots.contains(device) {
            serde_json::Map::new()
        } else {
            self.device_defaults.clone()
        };
        if let Some(device) = self.devices.get(device) {
            overlay.extend(device.clone());
        }
        wire::ClientPreferences {
            revision: self.revision,
            shared_json: serde_json::Value::Object(self.shared.clone()).to_string(),
            device_json: serde_json::Value::Object(overlay).to_string(),
            can_import_profile: self.can_import(),
        }
    }
}

fn validate_device(device: &str) -> Result<(), SaveError> {
    if device.is_empty()
        || device.len() > 64
        || !device
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(SaveError::Invalid);
    }
    Ok(())
}

pub(super) fn parse_document(
    json: Option<&str>,
) -> Result<Option<serde_json::Map<String, serde_json::Value>>, SaveError> {
    json.map(|json| {
        if json.len() > DOCUMENT_LIMIT {
            return Err(SaveError::Invalid);
        }
        serde_json::from_str(json).map_err(|_invalid_json| SaveError::Invalid)
    })
    .transpose()
}

#[cfg(test)]
#[path = "client_preferences_tests.rs"]
mod tests;
