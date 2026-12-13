//! Resolve host aliases for fail-closed path guards and validate preset dependencies.

use std::path::{Path, PathBuf};

use crate::paths::normalize as safety_path;
use anyhow::Result;

use crate::config::Config;
use crate::presets::{SandboxPreset, Table};

use super::state_root;

/// Ordinary binds may select a platform path list with `${VAR:paths}`.
/// Keep entries literal, omit empty entries, and validate each path independently.
/// Other fields retain single-path expansion because they own individual state roots.
pub(super) fn expand_bind_paths(
    raw: &str,
    environment: &crate::desktop::Environment,
) -> Vec<String> {
    if let Some(name) = raw
        .strip_prefix("${")
        .and_then(|s| s.strip_suffix(":paths}"))
    {
        return environment
            .get_os(name)
            .map(|value| {
                std::env::split_paths(value)
                    .filter(|path| !path.as_os_str().is_empty())
                    .map(|path| path.to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
    }
    vec![environment.expand(raw)]
}

/// The host user's tmux socket directory, shared by slopd's server and the user's own.
pub(crate) fn host_tmux_dir() -> PathBuf {
    std::env::var_os("TMUX_TMPDIR")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join(format!("tmux-{}", nix::unistd::getuid().as_raw()))
}

/// Reject paths that expose daemon credentials, configuration, preset definitions, or private session state.
/// Also reject ancestors and descendants of these protected paths.
pub fn refused(path: &str) -> Option<String> {
    refused_path(path, false, false)
}

/// Like `refused`, for a path bound at its own location. The sandbox re-hides every
/// protected path after such binds, so an ancestor (protecting `~/.config`) is allowed.
pub(crate) fn refused_in_place(path: &str) -> Option<String> {
    refused_path(path, true, true)
}

/// Daemon state no sandbox may see. The launch hides each path unconditionally.
/// The data root is hidden as a whole, so the board database, stores and any file slopd
/// adds there later stay out of reach; the named entries inside it come first only so a
/// refusal names what a path would expose. Private copies, profiles and persistent /tmp
/// are bound from their sources under it after this hide.
pub(crate) fn protected_paths() -> Vec<(&'static str, PathBuf)> {
    vec![
        ("daemon configuration stores", crate::paths::config_root()),
        ("agent records", crate::paths::data_root().join("agents")),
        (
            "host shell records",
            crate::paths::data_root().join("host_shells"),
        ),
        (
            "worktree records",
            crate::paths::data_root().join("worktrees"),
        ),
        ("task records", crate::paths::data_root().join("tasks")),
        (
            "agent credentials",
            crate::paths::data_root().join("credentials.toml"),
        ),
        (
            "workspace recovery journal",
            crate::paths::data_root().join("workspace.save-journal"),
        ),
        ("daemon configuration and token", Config::path_in_use()),
        ("daemon endpoint file and token", crate::endpoint::path()),
        ("the preset files", Table::dir()),
        ("session private state", state_root()),
        ("app profiles", crate::profiles::root()),
        // Last: the named entries above give the more specific refusal.
        ("daemon data", crate::paths::data_root()),
    ]
}

fn refused_path(path: &str, optional_bind: bool, in_place: bool) -> Option<String> {
    let path = match safety_path(Path::new(path)) {
        Ok(path) => path,
        // An optional mount can be absent through a dangling parent symlink.
        Err(_) if optional_bind && matches!(Path::new(path).try_exists(), Ok(false)) => {
            return None;
        }
        Err(error) => return Some(format!("an unresolved safety path: {error:#}")),
    };
    if path == Path::new("/") {
        return Some("the whole filesystem".into());
    }
    if let Some(home) = dirs::home_dir() {
        match safety_path(&home) {
            Ok(home) if home == path => return Some("the whole home directory".into()),
            Err(error) => return Some(format!("an unresolved home path: {error:#}")),
            _ => {}
        }
    }

    for (what, kept) in protected_paths() {
        let kept = match safety_path(&kept) {
            Ok(kept) => kept,
            Err(error) => return Some(format!("an unresolved protected path: {error:#}")),
        };
        if path.starts_with(&kept) || (!in_place && kept.starts_with(&path)) {
            return Some(what.into());
        }
    }
    None
}

/// Hiding is always safe except for the paths every launch needs.
fn refused_hide(path: &str) -> Option<&'static str> {
    let path = safety_path(Path::new(path)).ok()?;
    if path == Path::new("/") {
        return Some("the whole filesystem");
    }
    let home = dirs::home_dir().and_then(|home| safety_path(&home).ok());
    (home.as_deref() == Some(path.as_path())).then_some("the whole home directory")
}

/// Check aliases as well as literal spellings when a source could expose private originals.
pub(super) fn overlaps(left: &str, right: &str) -> bool {
    let (Ok(left), Ok(right)) = (safety_path(Path::new(left)), safety_path(Path::new(right)))
    else {
        return true; // An unresolved alias cannot establish disjointness.
    };
    left.starts_with(&right) || right.starts_with(&left)
}

/// Nested roots share private storage ancestors. Preparing either first can make
/// the other look initialized, so reject this ambiguity before creating copies.
pub(super) fn validate_private_roots<'a>(
    roots: impl Iterator<Item = &'a String>,
    environment: &crate::desktop::Environment,
) -> Result<()> {
    let roots = roots
        .map(|raw| environment.expand(raw))
        .filter(|path| !path.is_empty())
        .map(|path| {
            let literal = PathBuf::from(path);
            let resolved = safety_path(&literal)?;
            Ok((literal, resolved))
        })
        .collect::<Result<Vec<_>>>()?;
    for (index, (root, resolved)) in roots.iter().enumerate() {
        for (other, other_resolved) in roots.iter().take(index) {
            // Literal paths determine private storage; resolved paths determine
            // host overlap. An intermediate symlink can make these disagree.
            if [(root, other), (resolved, other_resolved)]
                .iter()
                .any(|(a, b)| a != b && (a.starts_with(b) || b.starts_with(a)))
            {
                anyhow::bail!(
                    "private roots {} and {} overlap; use one private root with seed entries",
                    root.display(),
                    other.display()
                );
            }
        }
    }
    Ok(())
}

/// Validate a sandbox preset before bwrap uses it or the API saves it.
/// This check keeps safety rules consistent for API requests and manual file changes.
pub fn validate_preset(p: &SandboxPreset, table: &Table) -> Result<()> {
    let environment = crate::desktop::Environment::inherited();
    validate_preset_fields(p, table, &environment)?;
    let mut visiting = vec![p.name.clone()];
    for required in &p.requires {
        validate_preset_name_inner(required, table, &mut visiting, &environment)?;
    }
    Ok(())
}

/// Validate a named preset and all its dependencies.
/// Reject the preset if any dependency is invalid.
/// This prevents runtime selection from applying an incomplete set of required presets.
pub fn validate_preset_name(name: &str, table: &Table) -> Result<()> {
    validate_name_with_environment(name, table, &crate::desktop::Environment::inherited())
}

pub(super) fn validate_name_with_environment(
    name: &str,
    table: &Table,
    environment: &crate::desktop::Environment,
) -> Result<()> {
    validate_preset_name_inner(name, table, &mut Vec::new(), environment)
}

fn validate_preset_name_inner(
    name: &str,
    table: &Table,
    visiting: &mut Vec<String>,
    environment: &crate::desktop::Environment,
) -> Result<()> {
    if visiting.iter().any(|seen| seen == name) {
        anyhow::bail!("Sandbox preset {name:?} has a dependency cycle.");
    }
    let p = table
        .sandbox(name)
        .ok_or_else(|| anyhow::anyhow!("Sandbox preset {name:?} does not exist."))?;
    validate_preset_fields(p, table, environment)?;
    visiting.push(name.to_string());
    for required in &p.requires {
        validate_preset_name_inner(required, table, visiting, environment)?;
    }
    visiting.pop();
    Ok(())
}

fn validate_preset_fields(
    p: &SandboxPreset,
    table: &Table,
    environment: &crate::desktop::Environment,
) -> Result<()> {
    validate_preset_paths(p, environment)?;
    for required in &p.requires {
        if required == &p.name {
            anyhow::bail!("Sandbox preset {:?} cannot require itself.", p.name);
        }
        if table.sandbox(required).is_none() {
            anyhow::bail!(
                "Sandbox preset {:?} requires sandbox preset {:?}, but it does not exist.",
                p.name,
                required
            );
        }
    }
    Ok(())
}

/// Rule paths are literal: a pattern would silently match nothing. Hiding is safe except
/// for the whole host or home; in-place binds may cover an ancestor of daemon state.
fn check_rule_path(
    p: &SandboxPreset,
    kind: &str,
    raw: &str,
    expanded: &str,
    ordinary_bind: bool,
) -> Result<()> {
    let in_place = ordinary_bind || kind == "cache";
    if in_place && raw.contains(['*', '?', '[']) {
        anyhow::bail!(
            "Sandbox preset {:?} {kind} path {raw:?} contains a wildcard; list each path.",
            p.name
        );
    }
    if kind == "hidden" {
        if let Some(what) = refused_hide(expanded) {
            anyhow::bail!(
                "Sandbox preset {:?} hidden path {raw:?} would hide {what}.",
                p.name
            );
        }
        return Ok(());
    }
    if let Some(what) = refused_path(expanded, ordinary_bind, in_place) {
        anyhow::bail!(
            "Sandbox preset {:?} {kind} path {raw:?} exposes {what}.",
            p.name
        );
    }
    Ok(())
}

/// A profile path replaces part of the home directory; anything else has no profile copy.
fn validate_profile_path(p: &SandboxPreset, raw: &str, expanded: &str) -> Result<()> {
    let home = dirs::home_dir().unwrap_or_default();
    anyhow::ensure!(
        Path::new(expanded).starts_with(&home),
        "Sandbox preset {:?} profile path {raw:?} must be in the home directory.",
        p.name
    );
    Ok(())
}

fn validate_preset_paths(
    p: &SandboxPreset,
    environment: &crate::desktop::Environment,
) -> Result<()> {
    validate_private_roots(p.private.iter(), environment)?;
    if p.name.trim().is_empty() {
        anyhow::bail!("Enter a sandbox preset name.");
    }
    if p.requires.iter().any(|name| name.trim().is_empty()) {
        anyhow::bail!("Sandbox preset {:?} has a dependency with no name.", p.name);
    }

    for (kind, paths) in [
        ("hidden", p.hide.as_slice()),
        ("read-only", p.ro.as_slice()),
        ("read-write", p.rw.as_slice()),
        ("cache", p.cache.as_slice()),
        ("device", p.dev.as_slice()),
        ("private", p.private.as_slice()),
        ("profile", p.profile.as_slice()),
        ("seed", p.seed.as_slice()),
        ("skip", p.skip.as_slice()),
        ("shared", p.shared.as_slice()),
    ] {
        for raw in paths {
            let ordinary_bind = matches!(kind, "hidden" | "read-only" | "read-write" | "device");
            let expanded_paths = if ordinary_bind {
                expand_bind_paths(raw, environment)
            } else {
                vec![environment.expand(raw)]
            };
            for expanded in expanded_paths {
                if expanded.is_empty() {
                    continue;
                }
                // Launch runs from the project directory, not the daemon's cwd.
                // A relative spelling could therefore mount a different host source.
                if !Path::new(&expanded).is_absolute() {
                    anyhow::bail!(
                        "Sandbox preset {:?} {kind} path {raw:?} must be absolute after expansion.",
                        p.name
                    );
                }
                if kind == "profile" {
                    validate_profile_path(p, raw, &expanded)?;
                }
                // Private copies mirror the literal spelling, so `..` cannot be overlaid.
                if matches!(kind, "private" | "profile")
                    && Path::new(&expanded)
                        .components()
                        .any(|part| part == std::path::Component::ParentDir)
                {
                    anyhow::bail!(
                        "Sandbox preset {:?} {kind} path {raw:?} must not contain '..'.",
                        p.name
                    );
                }
                check_rule_path(p, kind, raw, &expanded, ordinary_bind)?;
            }
        }
    }

    let private: Vec<PathBuf> = p
        .private
        .iter()
        .filter_map(|raw| {
            let expanded = environment.expand(raw);
            (!expanded.is_empty()).then(|| safety_path(Path::new(&expanded)))
        })
        .collect::<Result<_>>()?;

    for (kind, paths) in [("seed", p.seed.as_slice()), ("skip", p.skip.as_slice())] {
        for raw in paths {
            let expanded = environment.expand(raw);
            if expanded.is_empty() {
                continue;
            }
            let path = safety_path(Path::new(&expanded))?;
            if !private.iter().any(|root| path.starts_with(root)) {
                anyhow::bail!(
                    "Sandbox preset {:?} {kind} path {raw:?} must be inside a private path.",
                    p.name
                );
            }
        }
    }

    for raw in &p.shared {
        let expanded = environment.expand(raw);
        if expanded.is_empty() {
            anyhow::bail!(
                "Sandbox preset {:?} shared path {raw:?} contains an unset variable.",
                p.name
            );
        }
        if Path::new(&expanded).exists() && !Path::new(&expanded).is_file() {
            anyhow::bail!(
                "Sandbox preset {:?} shared path {raw:?} is not a regular file.",
                p.name
            );
        }
        let path = safety_path(Path::new(&expanded))?;
        if !private.iter().any(|root| path.starts_with(root)) {
            anyhow::bail!(
                "Sandbox preset {:?} shared path {raw:?} must be inside a private path.",
                p.name
            );
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "paths_tests.rs"]
mod tests;
