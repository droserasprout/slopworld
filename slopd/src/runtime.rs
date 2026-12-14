//! Runtime capability discovery and sidecar configuration validation.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use anyhow::{Context, Result, bail};
use serde::Serialize;

use crate::config::{Config, Limits};

pub const SIDECAR: &str = "sidecar";

/// Runtime differences that affect native client controls. The default is the Linux host daemon.
/// Only the sidecar image sets `SLOPD_RUNTIME=sidecar`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Capabilities {
    pub runtime: &'static str,
    pub hostname: String,
    pub radio_relay: bool,
    pub shared_audio_transport: bool,
    pub audio_playback: bool,
    pub ncspot: bool,
    pub songrec: bool,
    pub librespot: bool,
    /// Sockets pace live frames to the client's acknowledgements (`api/ws/flow.rs`).
    pub frame_acks: bool,
    /// `GET /api/files/find` looks files up by name (`files/find.rs`).
    pub find_files: bool,
    pub landlock_available: bool,
    pub desktop_open: bool,
    pub per_session_limits: bool,
    pub host_network_is_container: bool,
    pub host_terminals_are_container: bool,
    pub terminal: TerminalCapabilities,
}

/// Limits shared by the daemon and clients.
/// The daemon uses these values to limit allocations and scroll requests.
/// Clients use them to limit caches and UI calculations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TerminalCapabilities {
    pub scrollback_lines: u32,
    pub min_cols: u16,
    pub max_cols: u16,
    pub min_rows: u16,
    pub max_rows: u16,
}

pub fn is_sidecar() -> bool {
    std::env::var("SLOPD_RUNTIME").is_ok_and(|value| value == SIDECAR)
}

/// The host audio probe is cached and runs off the runtime thread; an open shared output
/// already proves playback works, so it skips the probe.
pub async fn capabilities(output_open: bool) -> Capabilities {
    let sidecar = is_sidecar();
    let audio_playback =
        !sidecar && (output_open || crate::audio::host_output_available_cached().await);
    Capabilities {
        runtime: if sidecar { SIDECAR } else { "native" },
        hostname: hostname(),
        radio_relay: true,
        shared_audio_transport: true,
        audio_playback,
        ncspot: ncspot_available(),
        songrec: !sidecar && find_executable("songrec").is_some(),
        librespot: !sidecar && cfg!(target_os = "linux") && find_executable("librespot").is_some(),
        frame_acks: true,
        find_files: true,
        landlock_available: crate::worktrees::write_guard::available(),
        desktop_open: !sidecar,
        per_session_limits: !sidecar,
        host_network_is_container: sidecar,
        host_terminals_are_container: sidecar,
        terminal: terminal_capabilities(),
    }
}

pub(crate) fn terminal_capabilities() -> TerminalCapabilities {
    TerminalCapabilities {
        scrollback_lines: crate::tmux::SCROLLBACK_LINES,
        min_cols: crate::shared::protocol::TERMINAL_MIN_COLS,
        max_cols: crate::shared::protocol::TERMINAL_MAX_COLS,
        min_rows: crate::shared::protocol::TERMINAL_MIN_ROWS,
        max_rows: crate::shared::protocol::TERMINAL_MAX_ROWS,
    }
}

/// Check whether the daemon can start the optional Spotify player.
/// Settings and the jukebox use this capability to show availability before the user selects the player.
pub fn ncspot_available() -> bool {
    if !cfg!(target_os = "linux") || is_sidecar() {
        return false;
    }

    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| executable(dir.join("ncspot")))
}

/// Find executables through the daemon's PATH.
/// Settings uses this snapshot for native and sidecar deployments.
/// An empty path means the daemon cannot find the executable in its environment.
pub fn whereis() -> Vec<BinaryLocation> {
    const NAMES: &[&str] = &[
        "tmux",
        "bwrap",
        "pasta",
        "systemd-run",
        "ps",
        "rg",
        "git",
        "env",
        "bash",
        "zsh",
        "fish",
        "nu",
        "pwsh",
        "sh",
        "claude",
        "codex",
        "opencode",
        "pi",
        "gio",
        "gdbus",
        "ncspot",
        "songrec",
        "librespot",
    ];

    NAMES
        .iter()
        .map(|name| BinaryLocation {
            name: (*name).into(),
            path: find_executable(name).unwrap_or_default(),
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BinaryLocation {
    pub name: String,
    pub path: String,
}

pub(crate) fn find_executable(name: &str) -> Option<String> {
    find_executable_in(name, &std::env::var_os("PATH")?)
}

/// Search the directories of `search_path` for an executable file called `name`.
pub(crate) fn find_executable_in(name: &str, search_path: &std::ffi::OsStr) -> Option<String> {
    std::env::split_paths(search_path)
        .map(|dir| dir.join(name))
        .find(|path| executable(path.clone()))
        .map(|path| path.to_string_lossy().into_owned())
}

/// Whether `path` is an executable regular file, as PATH lookups here judge it.
pub(crate) fn is_executable(path: &std::path::Path) -> bool {
    executable(path.to_path_buf())
}

pub(crate) fn executable(path: std::path::PathBuf) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub fn hostname() -> String {
    nix::sys::utsname::uname()
        .map(|name| name.nodename().to_string_lossy().into_owned())
        .unwrap_or_else(|_| "unknown".into())
}

pub fn validate_runtime_name() -> Result<()> {
    match std::env::var("SLOPD_RUNTIME") {
        Ok(value) if value != SIDECAR => {
            bail!("Unknown SLOPD_RUNTIME value {value:?}. Expected {SIDECAR:?}.")
        }
        Err(std::env::VarError::NotUnicode(_)) => bail!("SLOPD_RUNTIME must be valid UTF-8"),
        Ok(_) | Err(std::env::VarError::NotPresent) => Ok(()),
    }
}

pub fn validate_config(cfg: &Config) -> Result<()> {
    if !is_sidecar() {
        return Ok(());
    }
    validate_sidecar_config(cfg)
}

fn validate_sidecar_config(cfg: &Config) -> Result<()> {
    let bind = cfg
        .daemon
        .bind
        .parse::<SocketAddr>()
        .with_context(|| format!("bad sidecar bind address {:?}", cfg.daemon.bind))?;
    // Bind the IPv4 wildcard so Docker can publish the port on the host's loopback interface.
    // The entrypoint seeds `SLOPD_PORT` (7718 by default); endpoints/local.toml records it.
    if bind.ip() != IpAddr::V4(Ipv4Addr::UNSPECIFIED) {
        bail!(
            "Sidecar mode requires `[daemon] bind = \"0.0.0.0:<port>\"`. Docker publishes this port on host loopback only."
        );
    }
    if cfg.daemon.token.trim().is_empty() {
        bail!("Sidecar mode requires a non-empty [daemon] token");
    }
    for session in &cfg.sessions {
        validate_sidecar_limits(&session.limits)
            .with_context(|| format!("session {:?}", session.name))?;
    }
    Ok(())
}

pub fn validate_limits(limits: &Limits) -> Result<()> {
    if is_sidecar() {
        validate_sidecar_limits(limits)?;
    }
    Ok(())
}

fn validate_sidecar_limits(limits: &Limits) -> Result<()> {
    if !limits.is_empty() {
        bail!(
            "Per-agent resource limits are unavailable in sidecar mode. Set the outer container budget instead."
        );
    }
    Ok(())
}

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod tests;
