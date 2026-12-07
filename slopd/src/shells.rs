//! Login shells this computer offers, from `/etc/shells`: the choices for the shell
//! settings. Running a shell by name is `sandbox::is_shell_command`'s.

use std::path::Path;

const SHELLS: &str = "/etc/shells";

/// The shells listed in `/etc/shells` that exist, by name, each once, sorted.
pub(crate) fn list() -> Vec<String> {
    let text = std::fs::read_to_string(SHELLS).unwrap_or_default();
    parse(&text, |path| Path::new(path).is_file())
}

/// Whether a command name runs a shell: one `is_shell_command` knows, or any listed in
/// `/etc/shells`, so every shell the settings offer can be saved and run.
pub(crate) fn runs(name: &str) -> bool {
    crate::sandbox::is_shell_command(name)
        || (!name.contains('/') && list().iter().any(|shell| shell == name))
}

fn parse(text: &str, exists: impl Fn(&str) -> bool) -> Vec<String> {
    let mut names: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with('/') && exists(line))
        .filter_map(|line| Path::new(line).file_name()?.to_str().map(str::to_owned))
        .collect();
    names.sort();
    names.dedup();
    names
}

#[cfg(test)]
#[path = "shells_tests.rs"]
mod tests;
