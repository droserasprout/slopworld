//! Atomic timer claim and outcome storage. The coordinator claims before delivering input.
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Occurrence {
    pub(super) at: u64,
    pub(super) calendar_at: u64,
    pub(super) outcome: String,
    pub(super) key: String,
}

pub(super) struct Records {
    pub(super) path: PathBuf,
}

pub(super) enum History {
    Read(BTreeMap<String, Occurrence>),
    // The unreadable file was moved aside; scheduling continues from an empty map.
    Quarantined(String),
}

impl Records {
    pub(super) async fn load(&self) -> Result<BTreeMap<String, Occurrence>> {
        match tokio::fs::read_to_string(&self.path).await {
            Ok(text) => Ok(serde_json::from_str(&text)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(error) => Err(error.into()),
        }
    }

    /// Load for scheduling. Unparseable history would otherwise stop every timer, so it
    /// is renamed aside and kept for inspection. Read errors still fail the pass.
    pub(super) async fn load_or_quarantine(&self) -> Result<History> {
        let text = match tokio::fs::read_to_string(&self.path).await {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(History::Read(BTreeMap::new()));
            }
            Err(error) => return Err(error.into()),
        };
        let error = match serde_json::from_str(&text) {
            Ok(records) => return Ok(History::Read(records)),
            Err(error) => error,
        };
        let mut aside = self.path.clone().into_os_string();
        aside.push(format!(".corrupt-{}", crate::clock::unix_ms()));
        let aside = PathBuf::from(aside);
        tokio::fs::rename(&self.path, &aside).await?;
        tracing::error!(
            path = %self.path.display(),
            kept = %aside.display(),
            %error,
            "timer history unreadable; moved aside"
        );
        Ok(History::Quarantined(format!(
            "Timer history unreadable; kept as {}",
            aside.display()
        )))
    }

    pub(super) async fn save(&self, records: &BTreeMap<String, Occurrence>) -> Result<()> {
        crate::paths::write_atomic_async(&self.path, &serde_json::to_string(records)?, Some(0o600))
            .await
    }
}
