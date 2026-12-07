//! The accounts usage is read for: one per Claude Code or Codex login among the app's
//! profiles, profiles on the same account sharing it. Polling owns the schedules.

use std::path::PathBuf;

use crate::config::{DEFAULT_CLAUDE_CREDENTIALS, DEFAULT_OPENAI_CREDENTIALS, Daemon};

/// Separates an account's suffix from a window key or source: `claude_session~work`.
pub(crate) const SEPARATOR: char = '~';

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Account {
    /// `anthropic`, or `anthropic~work` for every account after the first.
    pub(super) source: String,
    /// Appended to each window key of this account; empty for the first account.
    pub(super) suffix: String,
    /// Appended to each window label when there is more than one account.
    pub(super) label: String,
    /// Who the login belongs to, stable while profiles come and go: a poller follows it, not
    /// its position among the accounts.
    pub(super) id: String,
    pub(super) credentials: PathBuf,
}

/// Reads a provider's login override from the settings.
type Override = fn(&Daemon) -> &str;

/// The app whose profiles hold a provider's logins, its settings override and host default.
fn provider(provider: &str) -> Option<(&'static str, Override, &'static str)> {
    match provider {
        "anthropic" => Some((
            "claude",
            |d| &d.claude_credentials,
            DEFAULT_CLAUDE_CREDENTIALS,
        )),
        "openai" => Some((
            "codex",
            |d| &d.openai_credentials,
            DEFAULT_OPENAI_CREDENTIALS,
        )),
        _ => None,
    }
}

/// The accounts to poll for a provider, the default profile's first. A settings-file
/// override pins one file. With no profile logged in there is none: this computer's own
/// login is never read, as agents never run on it.
pub(super) fn accounts(d: &Daemon, source: &'static str) -> Vec<Account> {
    let Some((app, configured, host)) = provider(source) else {
        return Vec::new();
    };
    let single = |credentials: PathBuf| {
        vec![Account {
            source: source.into(),
            suffix: String::new(),
            label: String::new(),
            id: credentials.to_string_lossy().into_owned(),
            credentials,
        }]
    };
    let configured = configured(d).trim();
    // Settings saved before profiles spell the host default out, with `~` or expanded; it is
    // no override.
    if !configured.is_empty() && crate::config::expand(configured) != crate::config::expand(host) {
        return single(crate::config::expand(configured).into());
    }
    let logins = crate::profiles::logins(app);
    let several = logins.len() > 1;
    logins
        .into_iter()
        .enumerate()
        .map(|(index, login)| {
            let suffix = if index == 0 {
                String::new()
            } else {
                format!(
                    "{SEPARATOR}{}",
                    login.profiles.first().map_or("", String::as_str)
                )
            };
            Account {
                source: format!("{source}{suffix}"),
                suffix,
                label: if several {
                    format!(" · {}", login.profiles.join(", "))
                } else {
                    String::new()
                },
                credentials: login.path,
                id: login.account,
            }
        })
        .collect()
}

/// A copy of the settings whose login override is this account's file, for the provider
/// pipelines and the credential watch, which read the login from the settings.
pub(super) fn settings_for(d: &Daemon, source: &str, account: &Account) -> Daemon {
    let mut d = d.clone();
    let path = account.credentials.to_string_lossy().into_owned();
    match base(source) {
        "anthropic" => d.claude_credentials = path,
        "openai" => d.openai_credentials = path,
        _ => {}
    }
    d
}

/// Mark a poll's windows as this account's: keys get its suffix, labels its profiles.
pub(super) fn claim(snapshot: &mut super::Snapshot, account: &Account) {
    for window in &mut snapshot.windows {
        if !account.suffix.is_empty() && !window.key.contains(SEPARATOR) {
            window.key.push_str(&account.suffix);
        }
        if !account.label.is_empty() && !window.label.ends_with(&account.label) {
            window.label.push_str(&account.label);
        }
    }
}

/// A key or source without its account suffix.
pub(super) fn base(key: &str) -> &str {
    key.split_once(SEPARATOR).map_or(key, |(base, _)| base)
}

/// The account suffix of a key or source, with its separator; empty for the first account.
pub(super) fn suffix(key: &str) -> &str {
    key.find(SEPARATOR)
        .and_then(|at| key.get(at..))
        .unwrap_or("")
}

#[cfg(test)]
#[path = "accounts_tests.rs"]
mod tests;
