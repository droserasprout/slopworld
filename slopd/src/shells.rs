//! Login-shell choices from `/etc/shells` and their launch executables.

use std::collections::{BTreeMap, btree_map::Entry};
use std::path::Path;

const SHELLS: &str = "/etc/shells";

/// The executable shells listed in `/etc/shells`, by name, each once, sorted.
pub(crate) fn list() -> Vec<String> {
    let text = std::fs::read_to_string(SHELLS).unwrap_or_default();
    parse(&text, crate::runtime::is_executable)
        .into_keys()
        .map(str::to_owned)
        .collect()
}

/// Resolve a saved choice to its listed path. Common names also work via PATH
/// on systems that do not list them.
pub(crate) fn command(name: &str) -> Option<String> {
    listed_path(name).or_else(|| crate::sandbox::is_shell_command(name).then(|| name.to_owned()))
}

pub(crate) fn listed_path(name: &str) -> Option<String> {
    let text = std::fs::read_to_string(SHELLS).unwrap_or_default();
    listed_path_in(name, &text).map(str::to_owned)
}

fn listed_path_in<'a>(name: &str, text: &'a str) -> Option<&'a str> {
    parse(text, crate::runtime::is_executable)
        .get(name)
        .copied()
}

/// Recognize common shell commands and the executable names offered in settings.
pub(crate) fn runs(name: &str) -> bool {
    crate::sandbox::is_shell_command(name) || (!name.contains('/') && listed_path(name).is_some())
}

fn parse(text: &str, executable: impl Fn(&Path) -> bool) -> BTreeMap<&str, &str> {
    let mut shells = BTreeMap::new();
    for entry in text
        .lines()
        .map(str::trim)
        .filter(|entry| entry.starts_with('/'))
    {
        let path = Path::new(entry);
        if let Some(name) = path.file_name().and_then(|name| name.to_str())
            && let Entry::Vacant(slot) = shells.entry(name)
            && executable(path)
        {
            // Keep the first executable entry when two paths have the same basename.
            slot.insert(entry);
        }
    }
    shells
}

#[cfg(test)]
#[path = "shells_tests.rs"]
mod tests;
