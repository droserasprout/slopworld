//! Desktop-authorized image paste admission. Sandbox images owns import/storage policy;
//! the terminal boundary and existing queue own run lifetime and input ordering.

use super::*;
use crate::sandbox::images;

// The operation guard held by the caller keeps this owned target stable through import.
struct ImagePasteTarget {
    session: SessionCfg,
    run_id: u64,
}

impl SessionRuntime {
    /// Root client supplied bytes, independent of the daemon's desktop or filesystem.
    /// Caller retains the terminal operation guard through validation and queue admission.
    pub(crate) async fn paste_uploaded_image(
        self: &Arc<Self>,
        name: &str,
        bytes: Vec<u8>,
        expected_run: Option<u64>,
    ) -> Result<()> {
        let target = self.prepare_image_paste(name, expected_run).await?;
        let ImagePasteTarget { session, run_id } = target;
        let identity = session.state_id.clone();
        let imported =
            tokio::task::spawn_blocking(move || images::import_uploaded(&session, &bytes))
                .await??;
        self.commit_image_paste(name, &identity, run_id, imported)
            .await
    }

    async fn prepare_image_paste(
        &self,
        name: &str,
        expected_run: Option<u64>,
    ) -> Result<ImagePasteTarget> {
        let (session, run_id, host) = {
            let live = self.live.read().await;
            let row = live
                .get(name)
                .ok_or_else(|| anyhow!("no such session: {name}"))?;
            anyhow::ensure!(
                expected_run == Some(row.run_id),
                "paste belongs to a stale session run"
            );
            (row.cfg.clone(), row.run_id, row.role.is_host())
        };
        self.ensure_paste_ready(name).await?;
        let accepts = !host
            && accepts_image_paths(
                &self
                    .config_authority
                    .read_config()
                    .await
                    .command_name(&session),
            );
        anyhow::ensure!(accepts, "image paste requires a Codex or Claude agent");
        anyhow::ensure!(
            self.tmux.option(name, images::MOUNT_STATE).await.as_deref()
                == Some(session.state_id.as_str()),
            "restart this agent to enable image imports"
        );
        Ok(ImagePasteTarget { session, run_id })
    }

    async fn commit_image_paste(
        self: &Arc<Self>,
        name: &str,
        identity: &str,
        run_id: u64,
        imported: images::ImportedImage,
    ) -> Result<()> {
        anyhow::ensure!(
            self.live.read().await.get(name).is_some_and(|row| {
                row.cfg.state_id == identity && row.run_id == run_id && !row.role.is_host()
            }),
            "image import belongs to a stale session run"
        );
        // tmux paste_bytes supplies bracketed-paste markers when the application enables
        // them. Codex 0.162.0 paste_input.rs calls handle_paste_image_path for this event,
        // validates dimensions and attaches the local image. Claude Code reads an absolute
        // image path pasted alone the same way. No desktop clipboard mutation.
        self.queue_paste(name, imported.guest().as_bytes().to_vec())
            .await;
        imported.commit();
        Ok(())
    }
}

/// Agent presets whose composer attaches a readable image path delivered as one paste.
/// The client keeps its own list for choosing image fallback; this check authorizes upload.
pub(crate) fn accepts_image_paths(command: &str) -> bool {
    matches!(crate::presets::app_name(command), "codex" | "claude")
}

#[cfg(test)]
#[path = "images_tests.rs"]
mod tests;
