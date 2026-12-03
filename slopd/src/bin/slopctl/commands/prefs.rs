//! One-time import of local or daemon-side mod profile preferences.

use std::io::Read;
use std::path::PathBuf;

use clap::Subcommand;

use crate::http::{Endpoint, request};
use crate::shared::protocol::routes;

#[derive(Debug, PartialEq, Eq, Subcommand)]
pub(crate) enum PrefsCommand {
    /// Import before client preferences are first saved
    Import {
        /// Local TOML or XML file. Omit to use the daemon's game profile.
        path: Option<PathBuf>,
    },
}

impl PrefsCommand {
    pub(crate) fn run(self, endpoint: &Endpoint, session: &str, json: bool) -> Result<(), String> {
        let Self::Import { path } = self;
        let profile_text = path
            .as_ref()
            .map(|path| -> Result<String, String> {
                const LIMIT: u64 = 256 * 1024;
                let mut text = String::new();
                std::fs::File::open(path)
                    .and_then(|file| file.take(LIMIT + 1).read_to_string(&mut text))
                    .map_err(|error| format!("reading {}: {error}", path.display()))?;
                if text.len() as u64 > LIMIT {
                    return Err("profile settings exceed 256 KB".into());
                }
                Ok(text)
            })
            .transpose()?;
        let response = request(
            endpoint,
            session,
            "POST",
            routes::CLIENT_PREFERENCES_IMPORT,
            Some(serde_json::json!({ "profile_text": profile_text })),
        )?;
        if json {
            println!("{response}");
        } else {
            println!("Imported profile settings.");
        }
        Ok(())
    }
}
