//! Guarded errand identity allocation and live publication.
//! Application prepares executable settings and persists host records before publication.
use super::lifecycle::temp_dirs::{ClaimedDir, claim};
use super::*;
use std::collections::HashSet;

/// An unpublished reservation. The caller retains the exclusive session operation
/// from allocation through publication; dropping it creates no live or temporary state.
pub(crate) struct ErrandSlot {
    pub(crate) name: String,
    pub(crate) project: String,
    temporary_project: Option<(ProjectCfg, ClaimedDir)>,
    role: SessionRole,
    dimensions: Option<(u16, u16)>,
}

/// Fully prepared configuration and display state; no policy or persistence remains.
pub(crate) struct PreparedErrand {
    pub(crate) slot: ErrandSlot,
    pub(crate) session: SessionCfg,
    pub(crate) host_path: String,
}

impl SessionRuntime {
    pub(crate) async fn allocate_errand(
        &self,
        cfg: &Config,
        request: &LaunchRequest,
        project: &str,
        fresh: bool,
    ) -> Result<ErrandSlot> {
        assert!(
            self.session_write_operation_active(),
            "errand allocation requires session boundary"
        );
        let want = &request.options;
        let role = match request.execution {
            ExecutionSource::Host(HostLifetime::Persistent) => SessionRole::HostShell,
            ExecutionSource::Host(HostLifetime::Disposable) => SessionRole::HostAction,
            ExecutionSource::Template(_) | ExecutionSource::CloneAgent(_) => {
                SessionRole::Agent(AgentLifetime::Temporary)
            }
        };
        // Surviving panes without a live row and in-flight worker spawns still own their names.
        let mut tmux = self.tmux.list().await;
        tmux.extend(self.reserved_worker_names());
        let live = self.live.read().await;
        let preferred = if role == SessionRole::HostShell {
            crate::sandbox::host_session_name(project)
        } else {
            slug(&request.content.name)
        };
        let name = free_name(&live, cfg, &tmux, &preferred);
        check_name(&name)?;
        drop(live);
        let temporary_project = if fresh {
            Some(self.claim_temporary_project(cfg, &name).await?)
        } else {
            None
        };
        Ok(ErrandSlot {
            name,
            project: temporary_project
                .as_ref()
                .map_or_else(|| project.to_owned(), |(p, _)| p.name.clone()),
            temporary_project,
            role,
            dimensions: want.cols.zip(want.rows),
        })
    }

    /// Reserve a project name together with a new directory: a leftover one holds another
    /// errand's files, or someone else's.
    async fn claim_temporary_project(
        &self,
        cfg: &Config,
        base: &str,
    ) -> Result<(ProjectCfg, ClaimedDir)> {
        let mut on_disk = HashSet::new();
        loop {
            let name = {
                let temp = self.temp.read().await;
                free_project_name(cfg, &temp, &on_disk, base)
            };
            let dir = self.temp_root.join(crate::paths::temp_slug(&name));
            let project = ProjectCfg {
                dir: dir.to_string_lossy().into_owned(),
                name,
                temp: true,
                mounts: Vec::new(),
                ..Default::default()
            };
            // The session boundary keeps the name free without the state lock.
            match claim(&self.temp_root, &dir)? {
                Some(claimed) => return Ok((project, claimed)),
                None => on_disk.insert(project.name),
            };
        }
    }

    pub(crate) async fn publish_errand(&self, prepared: PreparedErrand) -> Result<String> {
        assert!(
            self.session_write_operation_active(),
            "errand publication requires session boundary"
        );
        let PreparedErrand {
            slot,
            session,
            host_path,
        } = prepared;
        let mut state = Live::new(session);
        state.role = slot.role;
        state.host_path = host_path;
        // Seed the terminal size before startup so the first output fits the pane.
        if let Some((cols, rows)) = slot.dimensions {
            state.cols = cols.clamp(
                crate::shared::protocol::TERMINAL_MIN_COLS,
                crate::shared::protocol::TERMINAL_MAX_COLS,
            );
            state.rows = rows.clamp(
                crate::shared::protocol::TERMINAL_MIN_ROWS,
                crate::shared::protocol::TERMINAL_MAX_ROWS,
            );
        }
        // Declared before the guards: a claim that is dropped removes its directory after them.
        let mut temporary_project = slot.temporary_project;
        let mut live = self.live.write().await;
        if live.contains_key(&slot.name) {
            bail!("session {} already exists", slot.name);
        }
        if temporary_project.is_some() {
            // Acquire both locks before either publication. Cancellation leaves neither row.
            let mut temp = self.temp.write().await;
            if let Some((project, claimed)) = temporary_project.take() {
                claimed.keep();
                temp.insert(project.name.clone(), project);
            }
            live.insert(slot.name.clone(), state);
        } else {
            live.insert(slot.name.clone(), state);
        }
        Ok(slot.name)
    }
}

#[cfg(test)]
#[path = "errands_tests.rs"]
mod tests;
