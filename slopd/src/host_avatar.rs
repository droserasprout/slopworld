//! The host's avatar: an image uploaded in Settings, else the desktop's own picture of
//! the daemon's user. Desktops keep it in different places; the first that exists wins.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// Larger uploads are refused; an avatar is shown at 24-36px.
pub(crate) const MAX_BYTES: usize = 2 * 1024 * 1024;

/// A readable avatar and where it came from.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Avatar {
    pub mime: &'static str,
    pub data: Vec<u8>,
    pub uploaded: bool,
}

fn stored(data: &Path) -> PathBuf {
    data.join("host").join("avatar")
}

/// AccountsService (GNOME, KDE and most display managers), then the older dotfiles.
fn system_candidates(home: &Path, user: &str) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if !user.is_empty() && !user.contains('/') {
        paths.push(Path::new("/var/lib/AccountsService/icons").join(user));
    }
    paths.push(home.join(".face.icon"));
    paths.push(home.join(".face"));
    paths
}

/// Image types every client renders, by their leading bytes; files carry no extension.
pub(crate) fn sniff(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if data.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP".as_slice()) {
        Some("image/webp")
    } else {
        None
    }
}

fn read_image(path: &Path) -> Option<(&'static str, Vec<u8>)> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES as u64 {
        return None;
    }
    let data = std::fs::read(path).ok()?;
    sniff(&data).map(|mime| (mime, data))
}

pub(crate) struct HostAvatar {
    data: PathBuf,
    home: PathBuf,
    user: String,
}

impl HostAvatar {
    pub(crate) fn new(data: PathBuf, home: PathBuf, user: String) -> Self {
        Self { data, home, user }
    }

    /// For the daemon's own user and data directory.
    pub(crate) fn from_env() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let user = std::env::var("USER").unwrap_or_default();
        Self::new(crate::paths::data_root(), home, user)
    }

    /// The upload, else the first readable system picture. An unreadable or
    /// unrecognised file is skipped as if it were missing.
    pub(crate) fn read(&self) -> Option<Avatar> {
        if let Some((mime, data)) = read_image(&stored(&self.data)) {
            return Some(Avatar {
                mime,
                data,
                uploaded: true,
            });
        }
        system_candidates(&self.home, &self.user)
            .iter()
            .find_map(|path| read_image(path))
            .map(|(mime, data)| Avatar {
                mime,
                data,
                uploaded: false,
            })
    }

    pub(crate) fn save(&self, data: &[u8]) -> Result<()> {
        anyhow::ensure!(data.len() <= MAX_BYTES, "The picture is larger than 2 MiB.");
        anyhow::ensure!(
            sniff(data).is_some(),
            "Use a PNG, JPEG, GIF or WebP picture."
        );
        crate::paths::write_atomic_bytes(&stored(&self.data), data, Some(0o600))
            .context("saving the avatar")
    }

    /// Drop the upload; the system picture shows again.
    pub(crate) fn remove(&self) -> Result<()> {
        match std::fs::remove_file(stored(&self.data)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(error).context("removing the avatar")
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
#[path = "host_avatar_tests.rs"]
mod tests;
