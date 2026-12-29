//! Session names and live-name allocation. Static configuration checks belong to config.

use super::*;
use std::collections::HashSet;

/// Leading characters tmux reads as target syntax or options (`$` still applies
/// after the exact-match `=`).
const TARGET_SIGILS: &[char] = &['$', '@', '%', '=', '!', '~', '+', '-', '{'];

const NAME_CHARACTERS: &str = "Enter a session name without whitespace, colon, or period.";

/// Characters tmux rewrites in a name it is given: it expands `#` as a format and stores `\`
/// escaped, so the session would not have the name the daemon addresses.
const REWRITTEN: &[char] = &['#', '\\'];

/// Longest name of a new session, in characters. Every session list carries the names, and tmux
/// refuses a command of about 16 KiB.
const MAX_NAME: usize = 100;

/// Longest generated name: it leaves room for `-worker` and a number.
const MAX_SLUG: usize = 80;

/// JavaScript, and so the client's copy of this rule, counts it as whitespace; Rust does not.
const BYTE_ORDER_MARK: char = '\u{feff}';

/// A new session's name: an exact tmux target ([`check_target`]) that tmux keeps as it is.
pub(crate) fn check_name(name: &str) -> Result<()> {
    check_target(name)?;
    if name.contains(BYTE_ORDER_MARK) {
        bail!("{NAME_CHARACTERS}");
    }
    if name.contains(REWRITTEN) {
        bail!("Do not use # or \\ in the session name.");
    }
    if name.chars().count() > MAX_NAME {
        bail!("Use at most {MAX_NAME} characters in the session name.");
    }
    Ok(())
}

/// Session names must be exact tmux targets: tmux splits `:` and `.`, treats `*?[`
/// as patterns, and ends a command at a trailing `;`. Enough for a saved name: some with `#`,
/// like `C#-zsh`, reach tmux unchanged and may be running.
pub(crate) fn check_target(name: &str) -> Result<()> {
    if name.is_empty()
        || name.contains(|c: char| c.is_whitespace() || c.is_control() || c == ':' || c == '.')
    {
        bail!("{NAME_CHARACTERS}");
    }
    if name.starts_with(TARGET_SIGILS) || name.contains(['*', '?', '[']) || name.ends_with(';') {
        bail!(
            "Start the session name with a letter or digit, and do not use * ? [ or a trailing semicolon."
        );
    }
    Ok(())
}

pub(super) fn slug(name: &str) -> String {
    name_slug(name, "library")
}

/// Normalize generated names into names `check_name` accepts.
pub(crate) fn name_slug(name: &str, fallback: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_whitespace()
            || ch.is_control()
            || ch == BYTE_ORDER_MARK
            || matches!(ch, ':' | '.' | '/' | '*' | '?' | '[' | ';')
            || REWRITTEN.contains(&ch)
        {
            if !out.ends_with('-') {
                out.push('-');
            }
        } else {
            out.push(ch);
        }
    }
    let out = out
        .trim_start_matches(TARGET_SIGILS)
        .chars()
        .take(MAX_SLUG)
        .collect::<String>()
        .trim_end_matches('-')
        .to_string();
    if out.is_empty() { fallback.into() } else { out }
}

#[expect(
    clippy::expect_used,
    reason = "finite session catalogs leave an unused increasing numeric suffix"
)]
pub(super) fn free_name(
    live: &HashMap<String, Live>,
    cfg: &Config,
    tmux: &[String],
    base: &str,
) -> String {
    let taken = |n: &str| {
        live.contains_key(n)
            || cfg.sessions.iter().any(|s| s.name == n)
            || cfg.host_terminals.iter().any(|tab| tab.name == n)
            || tmux.iter().any(|listed| listed == n)
    };

    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .map(|i| format!("{base}-{i}"))
        .find(|n| !taken(n))
        .expect("an increasing suffix eventually produces an unused session name")
}

#[expect(
    clippy::expect_used,
    reason = "finite project catalogs leave an unused increasing numeric suffix"
)]
pub(super) fn free_project_name(
    cfg: &Config,
    temp: &HashMap<String, ProjectCfg>,
    on_disk: &HashSet<String>,
    base: &str,
) -> String {
    let taken = |n: &str| cfg.project(n).is_some() || temp.contains_key(n) || on_disk.contains(n);
    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .map(|i| format!("{base}-{i}"))
        .find(|n| !taken(n))
        .expect("an increasing suffix eventually produces an unused project name")
}

#[cfg(test)]
#[path = "validation_tests.rs"]
mod tests;
