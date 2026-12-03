//! Root bearer operations for pairing and managing browser sessions.

use super::common::encode_component;
use crate::http::{Endpoint, request};
use crate::shared::protocol::routes;
use crate::shared::wire;
use clap::Subcommand;

#[derive(Debug, PartialEq, Eq, Subcommand)]
pub(crate) enum WebCommand {
    /// Generate a five-minute, one-time pairing code and URL
    Pair,
    /// List live browser sessions
    List,
    /// Revoke a live session and disconnect its sockets
    Revoke { id: String },
}

impl WebCommand {
    pub(crate) fn run(self, endpoint: &Endpoint, session: &str, json: bool) -> Result<(), String> {
        match self {
            Self::Pair => {
                let response = request(
                    endpoint,
                    session,
                    "POST",
                    routes::WEB_PAIR,
                    Some(serde_json::json!({})),
                )?;
                let pairing: wire::BrowserPairing =
                    serde_json::from_value(response).map_err(|error| error.to_string())?;
                let origin = pairing.origin.as_deref().unwrap_or(&endpoint.url);
                let url = format!(
                    "{}/pair#code={}",
                    origin.trim_end_matches('/'),
                    pairing.code
                );
                if json {
                    println!(
                        "{}",
                        serde_json::json!({ "code": pairing.code, "url": url })
                    );
                } else {
                    println!("{url}\nPairing code: {}", pairing.code);
                }
            }
            Self::List => {
                let response = request(endpoint, session, "GET", routes::WEB_SESSIONS, None)?;
                if json {
                    println!("{response}");
                } else {
                    let sessions: wire::BrowserSessions =
                        serde_json::from_value(response).map_err(|error| error.to_string())?;
                    for session in sessions.sessions {
                        println!("{}  {}", session.id, session.label);
                    }
                }
            }
            Self::Revoke { id } => {
                let path = routes::WEB_SESSION.replace(":id", &encode_component(&id));
                let response = request(endpoint, session, "DELETE", &path, None)?;
                if json {
                    println!("{response}");
                }
            }
        }
        Ok(())
    }
}
