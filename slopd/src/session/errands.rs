//! Guarded errand identity allocation and live publication.
//! Application prepares executable settings and persists host records before publication.
use super::*;

/// An unpublished reservation. The caller retains the exclusive session operation
/// from allocation through publication; dropping it creates no live or temporary state.
pub(crate) struct ErrandSlot {
    pub(crate) name: String,
    pub(crate) project: String,
    temporary_project: Option<ProjectCfg>,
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
            let temp = self.temp.read().await;
            let project_name = free_project_name(cfg, &temp, &name);
            Some(ProjectCfg {
                dir: crate::paths::temp_dir(&project_name),
                name: project_name,
                temp: true,
                mounts: Vec::new(),
                ..Default::default()
            })
        } else {
            None
        };
        Ok(ErrandSlot {
            name,
            project: temporary_project
                .as_ref()
                .map_or_else(|| project.to_owned(), |p| p.name.clone()),
            temporary_project,
            role,
            dimensions: want.cols.zip(want.rows),
        })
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
        let mut live = self.live.write().await;
        if live.contains_key(&slot.name) {
            bail!("session {} already exists", slot.name);
        }
        if let Some(project) = slot.temporary_project {
            // Acquire both locks before either publication. Cancellation leaves neither row.
            let mut temp = self.temp.write().await;
            temp.insert(project.name.clone(), project);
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
