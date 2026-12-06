//! Claude Code launch preparation. Presets own which host paths are shared; bind
//! owns how they are mounted.

use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};

use crate::presets::SandboxPreset;

/// Claude Code keeps first-run setup (theme, onboarding, folder trust) in
/// `~/.claude.json`, not under `~/.claude`. A read-write bind of a missing source
/// is skipped, so on a host that never ran Claude Code that setup went to the
/// sandbox's throwaway home and was asked for again at every launch. Create the
/// file so the shared mount exists from the first launch. `{}` is a valid empty
/// configuration; an empty file makes Claude Code warn that it was reset.
///
/// Launch only: preview must not create host files.
pub(super) fn prepare_state_file(
    presets: &[&SandboxPreset],
    home: &Path,
    environment: &crate::desktop::Environment,
) -> Result<()> {
    let state = home.join(".claude.json");
    let shared = presets
        .iter()
        .flat_map(|preset| &preset.rw)
        .any(|raw| Path::new(&environment.expand(raw)) == state);
    if !shared {
        return Ok(());
    }
    // create_new: never truncate a file that appeared since, such as one host
    // Claude Code is writing right now.
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&state)
    {
        Ok(mut file) => {
            tracing::info!("creating {} so Claude Code setup persists", state.display());
            file.write_all(b"{}\n")
                .with_context(|| format!("writing {}", state.display()))
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error).with_context(|| format!("creating {}", state.display())),
    }
}

#[cfg(test)]
#[path = "claude_tests.rs"]
mod tests;
