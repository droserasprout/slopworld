//! Host-path policy used while assembling sandbox mounts.
//!
//! Check every candidate path with the central `refused` guard.
//! Resolve effective preset paths and select existing host sources here.
//! This module does not generate bwrap arguments or permit additional paths.

use std::path::Path;

use crate::config::{Config, SessionCfg};
use crate::presets::SandboxPreset;

use crate::sandbox::paths::refused_in_place;
use crate::sandbox::{private_path, refused};

use super::access::Access;

pub(super) fn private_bind_paths(
    s: &SessionCfg,
    presets: &[&SandboxPreset],
    environment: &crate::desktop::Environment,
) -> anyhow::Result<Vec<(String, String)>> {
    let mut out: Vec<(String, String)> = Vec::new();
    for pr in presets {
        for path in &pr.private {
            let host = environment.expand(path);
            if host.is_empty() {
                continue;
            }
            // A skipped overlay would expose the original through covering binds.
            let copy = private_path(&s.state_id, &host).map_err(|error| {
                anyhow::anyhow!(
                    "cannot map private path {host} for session {:?}: {error:#}",
                    s.name
                )
            })?;
            // The host path or the prepared session-state copy must exist. Paths under /tmp/
            // never exist on the host (the skeleton mounts its own tmpfs there), but
            // Launch preparation creates the copy beforehand.
            if !Path::new(&host).exists() && !copy.exists() {
                continue;
            }
            if out.iter().any(|(_, seen)| seen == &host) {
                continue;
            }
            out.push((copy.to_string_lossy().into_owned(), host));
        }
    }
    Ok(out)
}

/// Returns existing regular files that presets may share read-write into private state.
/// Refused paths and directories are excluded so shared state cannot grant execution or reach
/// another session's secrets.
pub(super) fn shared_binds(
    presets: &[&SandboxPreset],
    environment: &crate::desktop::Environment,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for pr in presets {
        for path in &pr.shared {
            let host = environment.expand(path);
            if host.is_empty() || out.contains(&host) {
                continue;
            }
            if let Some(what) = refused(&host) {
                tracing::warn!("not sharing {host}: it reaches {what}");
                continue;
            }
            if !Path::new(&host).exists() {
                continue;
            }
            if !Path::new(&host).is_file() {
                tracing::warn!("not sharing {host}: shared paths are files, and this is not one");
                continue;
            }
            out.push(host);
        }
    }
    out
}

pub(super) struct TmuxSocketBind {
    pub(super) source: String,
    /// tmux refuses a socket directory others can access, so the launcher makes it 0700.
    pub(super) guest_dir: String,
    pub(super) target: String,
}

/// The host tmux server uses the host UID in its socket directory path.
/// A bwrap session preserves the daemon's UID in its user namespace.
/// For debug presets, mount only slopd's socket file, read-only, where tmux expects it.
/// The user's other tmux servers in that directory stay hidden.
pub(super) fn tmux_socket_bind(socket: &str) -> Option<TmuxSocketBind> {
    if socket.trim().is_empty() || socket.contains('/') {
        return None;
    }
    let uid = nix::unistd::getuid().as_raw();
    let host_socket = crate::sandbox::paths::host_tmux_dir().join(socket);
    // tmux creates the socket itself; refuse anything else at that name.
    match std::fs::symlink_metadata(&host_socket) {
        Ok(meta) if !meta.file_type().is_symlink() && !meta.is_dir() => {}
        _ => return None,
    }
    let source = host_socket.to_string_lossy().into_owned();
    if let Some(what) = refused(&source) {
        tracing::warn!("not exposing tmux socket {source}: it reaches {what}");
        return None;
    }
    let guest_dir = format!("/tmp/tmux-{uid}");
    let target = format!("{guest_dir}/{socket}");
    Some(TmuxSocketBind {
        source,
        guest_dir,
        target,
    })
}

/// The debug capability selects individual files without mounting their parent directory.
/// This prevents access to presets and other configuration files.
pub(super) fn daemon_config_binds() -> Vec<String> {
    let sidecar = crate::paths::config_root().join("sidecar");
    [
        Config::path_in_use(),
        crate::endpoint::path(),
        sidecar.join("config.toml"),
        sidecar.join("endpoints/local.toml"),
    ]
    .into_iter()
    .filter(|path| path.is_file())
    .map(|path| path.to_string_lossy().into_owned())
    .collect()
}

/// `/etc/resolv.conf` is commonly a symlink into `/run`, which is not mounted in the sandbox.
/// Bind the replacement onto the real target so the symlink still resolves inside bwrap.
pub(super) fn resolver_target() -> Option<String> {
    std::fs::canonicalize("/etc/resolv.conf")
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|target| target != "/etc/resolv.conf")
}

/// Preserve preset order across access modes. Within one preset, binds can expose
/// its hides, and device binds can override ordinary binds.
pub(super) fn preset_access(
    preset: &SandboxPreset,
    environment: &crate::desktop::Environment,
) -> Vec<(String, Access)> {
    let mut rules: Vec<_> = preset
        .hide
        .iter()
        .flat_map(|raw| crate::sandbox::paths::expand_bind_paths(raw, environment))
        .filter(|path| Path::new(path).is_absolute())
        .map(|path| (path, Access::Hide))
        .collect();
    for (fields, access) in [
        (&preset.ro, Access::Ro),
        (&preset.rw, Access::Rw),
        (&preset.cache, Access::Rw),
        (&preset.dev, Access::Dev),
    ] {
        rules.extend(
            paths(fields, environment)
                .into_iter()
                .map(|path| (path, access)),
        );
    }
    rules
}

/// Expand bind sources and omit missing paths.
/// Apply the guard here as well as during preset validation.
/// Configuration and preset data can remain after replacement of the binary that first accepted them.
pub(super) fn paths(paths: &[String], environment: &crate::desktop::Environment) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in paths {
        for path in super::super::paths::expand_bind_paths(raw, environment) {
            if path.is_empty() || out.contains(&path) {
                continue;
            }
            // Do not let the launch cwd reinterpret a source checked in the daemon cwd.
            if !Path::new(&path).is_absolute() {
                tracing::warn!("not binding {path}: preset paths must be absolute after expansion");
                continue;
            }
            if matches!(Path::new(&path).try_exists(), Ok(false)) {
                continue;
            }
            // Never mount paths that fail validation.
            if let Some(what) = refused_in_place(&path) {
                tracing::warn!("not binding {path}: it reaches {what}");
                continue;
            }
            out.push(path);
        }
    }
    out
}

/// A later private overlay only hides originals at the literal private path.
/// Reject aliases and descendants exposed at independent guest destinations.
pub(super) fn validate_private_sources<'a>(
    presets: &[&crate::presets::SandboxPreset],
    sources: impl Iterator<Item = &'a String>,
    environment: &crate::desktop::Environment,
) -> anyhow::Result<()> {
    let private: Vec<_> = presets
        .iter()
        .flat_map(|preset| &preset.private)
        .map(|path| environment.expand(path))
        .filter(|path| !path.is_empty())
        .collect();
    for source in sources {
        for root in &private {
            if super::super::paths::overlaps(source, root)
                && !Path::new(root).starts_with(Path::new(source))
            {
                anyhow::bail!("preset bind source {source} exposes private preset state {root}");
            }
        }
    }
    Ok(())
}
