//! Login-shell choices from `/etc/shells` and their launch executables.

use std::collections::{BTreeMap, btree_map::Entry};
use std::path::Path;

const SHELLS: &str = "/etc/shells";

/// The executable shells `/etc/shells` lists, by name, each with the first listed path.
/// Reading it stats every entry, so async code takes a [`Catalog::snapshot`] before
/// any state lock and reuses it for every row.
#[derive(Clone, Debug, Default)]
pub(crate) struct Catalog {
    paths: BTreeMap<String, String>,
}

impl Catalog {
    /// Read `/etc/shells` and check each entry. Blocking file I/O.
    pub(crate) fn read() -> Self {
        let text = std::fs::read_to_string(SHELLS).unwrap_or_default();
        Self::parse(&text, crate::runtime::is_executable)
    }

    /// [`Self::read`] on the blocking pool. Take it outside state locks.
    pub(crate) async fn snapshot() -> Self {
        tokio::task::spawn_blocking(Self::read)
            .await
            .unwrap_or_default()
    }

    fn parse(text: &str, executable: impl Fn(&Path) -> bool) -> Self {
        let mut paths = BTreeMap::new();
        for entry in text
            .lines()
            .map(str::trim)
            .filter(|entry| entry.starts_with('/'))
        {
            let path = Path::new(entry);
            if let Some(name) = path.file_name().and_then(|name| name.to_str())
                && let Entry::Vacant(slot) = paths.entry(name.to_owned())
                && executable(path)
            {
                // Keep the first executable entry when two paths have the same basename.
                slot.insert(entry.to_owned());
            }
        }
        Self { paths }
    }

    /// The listed names, sorted.
    pub(crate) fn names(&self) -> Vec<String> {
        self.paths.keys().cloned().collect()
    }

    pub(crate) fn listed_path(&self, name: &str) -> Option<&str> {
        self.paths.get(name).map(String::as_str)
    }

    /// Resolve a saved choice to its listed path. Common names also work via PATH
    /// on systems that do not list them.
    pub(crate) fn command(&self, name: &str) -> Option<String> {
        self.listed_path(name)
            .map(str::to_owned)
            .or_else(|| crate::sandbox::is_shell_command(name).then(|| name.to_owned()))
    }

    /// Recognize common shell commands and the executable names offered in settings.
    pub(crate) fn runs(&self, name: &str) -> bool {
        crate::sandbox::is_shell_command(name)
            || (!name.contains('/') && self.listed_path(name).is_some())
    }
}

/// The executable shells listed in `/etc/shells`, by name, each once, sorted.
pub(crate) fn list() -> Vec<String> {
    Catalog::read().names()
}

/// [`Catalog::command`] against a fresh read. Blocking.
pub(crate) fn command(name: &str) -> Option<String> {
    Catalog::read().command(name)
}

/// [`Catalog::listed_path`] against a fresh read. Blocking.
pub(crate) fn listed_path(name: &str) -> Option<String> {
    Catalog::read().listed_path(name).map(str::to_owned)
}

/// [`Catalog::runs`] without reading `/etc/shells` for common shell names. Blocking.
pub(crate) fn runs(name: &str) -> bool {
    crate::sandbox::is_shell_command(name)
        || (!name.contains('/') && Catalog::read().listed_path(name).is_some())
}

#[cfg(test)]
#[path = "shells_tests.rs"]
mod tests;
