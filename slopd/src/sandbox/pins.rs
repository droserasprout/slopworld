//! File-bind pins: the host identity of every single-file bind at launch, rechecked later.
//!
//! A bind on a file sits on that file's dentry. When the host replaces the file by rename
//! (`git config --global`, an editor save, Claude Code rewriting `~/.claude.json`), Linux
//! detaches every mount on the old dentry in other mount namespaces: a protected
//! `~/.gitconfig` turns writable and a profile `~/.claude.json` falls back to the host's.
//! Renaming over a bind's *source* instead leaves the sandbox on the replaced inode, so it
//! never sees the new file. Neither shows inside the sandbox, and a `$HOME` file cannot be
//! protected by its parent directory without hiding `$HOME` (SW-230, SW-468 D7).
//!
//! So a launch records the device and inode of each file it binds, both the source and the
//! host file the mount point sits on; inspection reports the paths whose identity changed.
//! `plan` owns the launch arguments this reads; `observe` reports the result.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::config::SessionCfg;

use super::mount_args::{MountArg, mount_args};

/// One host file a single-file bind depends on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Pin {
    pub(crate) path: String,
    dev: u64,
    ino: u64,
}

impl Pin {
    fn of(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        meta.is_file().then(|| Self {
            path: path.to_string_lossy().into_owned(),
            dev: meta.dev(),
            ino: meta.ino(),
        })
    }

    /// The host replaced or removed the file since launch.
    fn lapsed(&self) -> bool {
        Self::of(Path::new(&self.path)).is_none_or(|now| now != *self)
    }
}

/// The pins of every single-file bind in bwrap's mount arguments, in order.
pub(crate) fn from_args<'a>(args: impl IntoIterator<Item = &'a String>) -> Vec<Pin> {
    let mut layers = Vec::new();
    let mut pins: Vec<Pin> = Vec::new();
    for mount in mount_args(args) {
        match mount {
            MountArg::Bind { source, guest } if !source.is_dir() => {
                // A host resolver rewritten by its service exposes the same file after
                // detachment, so a lapse would only be noise.
                if !super::bind::resolver_service_file(source)
                    && let Some(pin) = Pin::of(source)
                {
                    pins.push(pin);
                    if let Some(pin) = host_dentry(&layers, guest).as_deref().and_then(Pin::of) {
                        pins.push(pin);
                    }
                }
            }
            _ => layers.push(mount),
        }
    }
    pins.sort_by(|a, b| a.path.cmp(&b.path));
    pins.dedup();
    pins
}

/// The host path of the dentry a guest mount point sits on: the latest mount over one of
/// its ancestors decides, whatever its depth. `None` inside a tmpfs.
fn host_dentry(layers: &[MountArg<'_>], guest: &Path) -> Option<PathBuf> {
    match layers
        .iter()
        .rev()
        .find(|layer| guest.starts_with(layer.guest()))?
    {
        MountArg::Bind {
            source,
            guest: root,
        } => Some(source.join(guest.strip_prefix(root).ok()?)),
        MountArg::Private(_) => None,
    }
}

fn path(session: &SessionCfg) -> Result<PathBuf> {
    Ok(super::state_dir(session)?.join("file-pins.json"))
}

/// Record the pins beside the saved launch plan. The guest never mounts this file.
pub(crate) async fn save(session: &SessionCfg, pins: Vec<Pin>) -> Result<()> {
    let path = path(session)?;
    let text = serde_json::to_string_pretty(&pins)? + "\n";
    crate::paths::write_unsynced(path.clone(), text)
        .await
        .with_context(|| format!("writing {}", path.display()))
}

/// Files whose binds no longer hold in the session's sandbox. Empty when the launch
/// recorded none.
pub(crate) fn lapsed(session: &SessionCfg) -> Result<Vec<String>> {
    let path = path(session)?;
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
    };
    let pins: Vec<Pin> = serde_json::from_str(&text)
        .with_context(|| format!("parsing file pins {}", path.display()))?;
    Ok(pins
        .into_iter()
        .filter(Pin::lapsed)
        .map(|pin| pin.path)
        .collect())
}

#[cfg(test)]
#[path = "pins_tests.rs"]
mod tests;
