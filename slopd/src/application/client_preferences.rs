//! Accepted client preferences and atomic persistence for their shared and device layers.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::{Context, Result};

use super::{Event, EventPublisher};
use crate::shared::wire;

pub(crate) const DOCUMENT_LIMIT: usize = 256 * 1024;
/// Past this, the least recently written device overlay is evicted.
const DEVICE_LIMIT: usize = 64;

#[derive(Clone, Default, serde::Deserialize, serde::Serialize)]
struct Preferences {
    revision: u64,
    shared: serde_json::Map<String, serde_json::Value>,
    devices: BTreeMap<String, serde_json::Map<String, serde_json::Value>>,
    #[serde(default)]
    device_written: BTreeMap<String, u64>,
}

pub(crate) struct Store {
    path: PathBuf,
    accepted: Mutex<Option<Preferences>>,
    /// Held across a whole save, so `accepted` is never locked during the disk write.
    saving: Mutex<()>,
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
            saving: Mutex::new(()),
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
        let mut accepted = self.accepted.lock().map_err(|_poisoned| poisoned())?;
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

    /// The caller holds `saving`.
    fn commit(&self, next: Preferences) -> Result<(), SaveError> {
        let encoded =
            serde_json::to_string(&next).map_err(|error| SaveError::Storage(error.into()))?;
        crate::paths::write_atomic(&self.path, &encoded, Some(0o600))
            .map_err(SaveError::Storage)?;
        let revision = next.revision;
        self.with_accepted(|accepted| {
            *accepted = next;
            Ok(())
        })?;
        self.events
            .emit(Event::ClientPreferencesChanged { revision });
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
        let _saving = self.saving.lock().map_err(|_poisoned| poisoned())?;
        let accepted = self.with_accepted(|accepted| Ok(accepted.clone()))?;
        if Some(accepted.revision) != update.expected_revision {
            return Err(SaveError::Conflict);
        }

        let mut next = accepted.clone();
        if let Some(shared) = shared {
            next.shared = shared;
        }
        let wrote_overlay = overlay.as_ref().is_some_and(|overlay| !overlay.is_empty());
        if let Some(overlay) = overlay {
            if overlay.is_empty() {
                next.devices.remove(device);
                next.device_written.remove(device);
            } else {
                next.devices.insert(device.to_owned(), overlay);
            }
        }
        if next.shared == accepted.shared && next.devices == accepted.devices {
            return Ok(accepted.view(device));
        }
        next.revision = next_revision(accepted.revision)?;
        if wrote_overlay {
            next.device_written.insert(device.to_owned(), next.revision);
        }
        next.evict_stale_devices(device);
        let view = next.view(device);
        self.commit(next)?;
        Ok(view)
    }
}

/// The accepted preferences may be half-updated after a panic under either lock, and the
/// lock stays poisoned: restart, so startup reads them from disk again.
fn poisoned() -> SaveError {
    crate::fatal::stop("the client preferences lock is poisoned");
    SaveError::Storage(anyhow::anyhow!("client preferences lock poisoned"))
}

fn next_revision(revision: u64) -> Result<u64, SaveError> {
    revision
        .checked_add(1)
        .ok_or_else(|| SaveError::Storage(anyhow::anyhow!("client preference revisions exhausted")))
}

impl Preferences {
    fn evict_stale_devices(&mut self, keep: &str) {
        while self.devices.len() > DEVICE_LIMIT {
            let stalest = self
                .devices
                .keys()
                .filter(|device| device.as_str() != keep)
                .min_by_key(|device| {
                    (
                        self.device_written.get(*device).copied().unwrap_or(0),
                        *device,
                    )
                })
                .cloned();
            let Some(stalest) = stalest else { break };
            self.devices.remove(&stalest);
            self.device_written.remove(&stalest);
        }
        let devices = &self.devices;
        self.device_written
            .retain(|device, _| devices.contains_key(device));
    }

    fn view(&self, device: &str) -> wire::ClientPreferences {
        let overlay = self.devices.get(device).cloned().unwrap_or_default();
        wire::ClientPreferences {
            revision: self.revision,
            shared_json: serde_json::Value::Object(self.shared.clone()).to_string(),
            device_json: serde_json::Value::Object(overlay).to_string(),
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
