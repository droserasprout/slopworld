//! The librespot Spotify Connect device behind "This device" Spotify. It runs in a
//! marked host terminal, like ncspot, so its one-time sign-in (paste the redirect URL)
//! and its log are visible; Spotify apps pick what it plays. Its audio never reaches a
//! sound device: `--passthrough` writes Spotify's Ogg Vorbis to a FIFO that
//! `audio::spotify` relays to browsers unchanged. librespot owns its credentials.
use super::{HostSessions, Music};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MARKER: &str = "@slopworld_librespot";

/// Runtime files: the FIFO, the onevent script and the track details it writes.
pub(crate) struct Layout {
    pub dir: PathBuf,
    pub fifo: PathBuf,
    pub event: PathBuf,
    /// Credentials and volume (`--system-cache`), kept across restarts.
    pub system_cache: PathBuf,
    pub audio_cache: PathBuf,
}

impl Layout {
    pub(crate) fn resolve() -> Result<Self> {
        anyhow::ensure!(
            cfg!(target_os = "linux") && !crate::runtime::is_slopcar(),
            "Spotify on this device requires a native Linux daemon"
        );
        let dir = dirs::runtime_dir()
            .context("librespot requires XDG_RUNTIME_DIR")?
            .join("slopworld-librespot");
        Ok(Self {
            fifo: dir.join("audio.ogg"),
            event: dir.join("event"),
            dir,
            system_cache: crate::paths::data_root().join("librespot"),
            audio_cache: crate::paths::cache_root().join("librespot"),
        })
    }

    /// librespot signs in by itself once its credentials are cached.
    pub(crate) fn signed_in(&self) -> bool {
        self.system_cache.join("credentials.json").is_file()
    }

    fn prepare(&self) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        for dir in [&self.dir, &self.system_cache, &self.audio_cache] {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
        match std::fs::symlink_metadata(&self.fifo) {
            Ok(meta) if std::os::unix::fs::FileTypeExt::is_fifo(&meta.file_type()) => {}
            Ok(_) => anyhow::bail!("{} exists and is not a FIFO", self.fifo.display()),
            Err(_) => {
                nix::unistd::mkfifo(&self.fifo, nix::sys::stat::Mode::from_bits_truncate(0o600))
                    .with_context(|| format!("creating {}", self.fifo.display()))?
            }
        }
        // Only track changes matter; the details replace the file atomically.
        let script = format!(
            "#!/bin/sh\n[ \"$PLAYER_EVENT\" = track_changed ] || exit 0\nd={}\nprintf '%s\\0%s\\0%s\\0' \"$TRACK_ID\" \"$NAME\" \"$ARTISTS\" > \"$d/track.$$\" && mv -f \"$d/track.$$\" \"$d/track\"\n",
            quote(&self.dir.display().to_string())
        );
        crate::paths::write_atomic(&self.event, &script, Some(0o700))?;
        Ok(())
    }

    fn command(&self, name: &str) -> String {
        let path = |path: &Path| quote(&path.display().to_string());
        let librespot = [
            "librespot".to_owned(),
            format!("--name {}", quote(name)),
            "--device-type computer".into(),
            "--backend pipe".into(),
            format!("--device {}", path(&self.fifo)),
            "--passthrough".into(),
            "--bitrate 320".into(),
            format!("--system-cache {}", path(&self.system_cache)),
            format!("--cache {}", path(&self.audio_cache)),
            "--cache-size-limit 1G".into(),
            // No redirect server: the terminal asks for the redirect URL instead, which
            // works from any browser, not only one on the daemon host.
            "--enable-oauth".into(),
            "--oauth-port 0".into(),
            format!("--onevent {}", path(&self.event)),
        ]
        .join(" ");
        // The terminal closes with librespot; on failure keep it open so the error, such
        // as a rejected sign-in code, stays readable. Host commands are split into words
        // and run without a shell, so the wrapper needs its own.
        let script = format!(
            "{librespot}; status=$?; [ \"$status\" -eq 0 ] || {{ printf '\\nlibrespot exited with status %s. Press Enter to close.\\n' \"$status\"; read -r _; }}"
        );
        format!("sh -c {}", quote(&script))
    }
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

impl crate::tmux::Tmux {
    pub(crate) async fn mark_librespot(&self, name: &str) -> Result<()> {
        self.set_option(name, MARKER, "1").await?;
        Ok(())
    }

    pub(crate) async fn is_librespot(&self, name: &str) -> bool {
        self.option(name, MARKER).await.as_deref() == Some("1")
    }
}

/// The opened device: its terminal, and whether it still needs a sign-in there.
pub(crate) struct Opened {
    pub session: String,
    pub sign_in: bool,
}

impl Music {
    async fn adopted_librespot(&self, sessions: &impl HostSessions) -> Option<String> {
        for name in sessions.host_sessions().await {
            if self.tmux.is_librespot(&name).await {
                return Some(name);
            }
        }
        None
    }

    /// After a daemon restart, read the output of a device that kept running.
    pub(super) async fn recover_librespot(&self, sessions: &impl HostSessions) {
        let Ok(layout) = Layout::resolve() else {
            return;
        };
        if let Some(session) = self.adopted_librespot(sessions).await {
            *self.librespot.lock().await = Some(session);
            self.spotify_feed.start(layout.fifo, layout.dir);
        }
    }

    pub(crate) async fn open_librespot(
        &self,
        sessions: &impl HostSessions,
        cols: Option<u16>,
        rows: Option<u16>,
    ) -> Result<Opened> {
        let layout = Layout::resolve()?;
        let mut current = self.librespot.lock().await;
        if current.is_none() {
            *current = self.adopted_librespot(sessions).await;
        }
        if let Some(name) = current.clone() {
            if self.tmux.is_librespot(&name).await {
                self.spotify_feed
                    .start(layout.fifo.clone(), layout.dir.clone());
                return Ok(Opened {
                    session: name,
                    sign_in: !layout.signed_in(),
                });
            }
            *current = None;
        }
        let output = crate::process::run_bounded(
            tokio::process::Command::new("librespot").arg("--version"),
            Duration::from_secs(3),
            crate::process::CaptureLimits {
                stdout: 4096,
                stderr: 4096,
            },
        )
        .await
        .context("install librespot on the daemon host first")?;
        anyhow::ensure!(output.status.success(), "librespot --version failed");
        let prepared = Layout::resolve()?;
        tokio::task::spawn_blocking(move || prepared.prepare().map(|()| prepared))
            .await
            .context("preparing librespot")??;
        // Start reading before librespot opens the FIFO, so its first write never blocks.
        self.spotify_feed
            .start(layout.fifo.clone(), layout.dir.clone());
        let device = format!("SlopWorld ({})", crate::runtime::hostname());
        let session = sessions
            .launch("Spotify device", layout.command(&device), cols, rows)
            .await?;
        if let Err(error) = self.tmux.mark_librespot(&session).await {
            sessions.stop(&session).await?;
            return Err(error);
        }
        *current = Some(session.clone());
        Ok(Opened {
            session,
            sign_in: !layout.signed_in(),
        })
    }
}

#[cfg(test)]
#[path = "librespot_tests.rs"]
mod tests;
