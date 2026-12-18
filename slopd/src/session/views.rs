//! Project live sessions into client views and publish session snapshots.

use super::*;

impl SessionRuntime {
    /// Build session views in name order, resolving launch policy and display metadata.
    pub async fn views(&self) -> Vec<SessionView> {
        let cfg = self.config().await;
        let worktrees = self.worktree_view_index().await;
        let projects = cfg.project_lookup();
        let table = crate::presets::table();
        let shells = crate::shells::Catalog::snapshot().await; // I/O: before the locks
        let live = self.live.read().await;
        let temp = self.temp.read().await;
        let parents = parent_index(&live);
        // An app with features flattens its whole preset to give its command line:
        // once per app for this list, not per row.
        let mut launch_cmds: HashMap<String, Option<String>> = HashMap::new();
        let mut launch_cmd = |name: &str| {
            launch_cmds
                .entry(name.to_owned())
                .or_insert_with(|| table.command(name).map(|preset| preset.cmd.clone()))
                .clone()
        };
        let mut out: Vec<SessionView> = live
            .values()
            .map(|l| {
                let agent = cfg.command_with(&l.cfg, &mut launch_cmd, &shells);
                let configured = projects.get(l.cfg.project.as_str());
                let p = configured.or_else(|| temp.get(&l.cfg.project));
                // Only configured projects group host shells. A surviving tmux pane
                // can still carry a temporary project name after restart.
                let display_project = if l.role.is_host() && configured.is_none() {
                    String::new()
                } else {
                    l.cfg.project.clone()
                };
                SessionView {
                    worktree: l.cfg.worktree.clone(),
                    worktree_name: worktrees
                        .get(&l.cfg.worktree)
                        .map(|w| w.name.clone())
                        .unwrap_or_default(),
                    id: l.cfg.state_id.clone(),
                    name: l.cfg.name.clone(),
                    label: l.cfg.label.clone().unwrap_or_default(),
                    project: display_project,
                    dir: if l.role.is_host() && !l.host_path.trim().is_empty() {
                        l.host_path.clone()
                    } else {
                        worktrees
                            .get(&l.cfg.worktree)
                            .filter(|w| p.is_some_and(|p| !p.id.is_empty() && w.project_id == p.id))
                            .map(|w| w.path.clone())
                            .unwrap_or_else(|| p.map(|p| p.dir.clone()).unwrap_or_default())
                    },
                    launch: SessionLaunchView {
                        workers: l.cfg.workers.clone(),
                        permissions: l.cfg.permissions.clone(),
                        command: l.cfg.command.clone(),
                        command_preset: cfg.command_name(&l.cfg),
                        cmd: l.cfg.cmd.clone(),
                        args: l.cfg.args.clone(),
                        sandbox: l.cfg.sandbox.clone(),
                        persistent_tmp: l.cfg.persistent_tmp,
                        agent: agent.clone(),
                        network: p.map(|p| cfg.network_of(&l.cfg, p)).unwrap_or_default(),
                        dns: p.map(|p| cfg.dns_of(&l.cfg, p)).unwrap_or_default(),
                        limits: p.map(|p| cfg.limits_of(&l.cfg, p)).unwrap_or(l.cfg.limits),
                        mounts: p.map(|p| p.mounts.clone()).unwrap_or_default(),
                        // Tasks own worker lifetimes independently of launch flags.
                        autostart: l.cfg.autostart && !l.cfg.worker,
                        auto_resume: l.cfg.auto_resume && !l.cfg.worker,
                        resume_supported: resume_supported(l, &agent),
                        initial_prompt: l.cfg.initial_prompt.clone(),
                        state_id: l.cfg.state_id.clone(),
                        profile: (!l.role.is_host())
                            .then(|| crate::profiles::launch_profile(&cfg, &l.cfg, &table))
                            .flatten(),
                    },
                    worker: SessionWorkerView {
                        parent_bound: !l.cfg.parent_id.is_empty(),
                        enabled: l.cfg.worker,
                        parent: parent_name(&l.cfg, &parents),
                        task_id: l.cfg.task_id.clone(),
                        durable: l.cfg.worker && l.role.is_durable_agent(),
                    },
                    // Ephemeral identifies non-durable-agent processes. Saved host-shell
                    // records independently retain tabs across stop and exit.
                    ephemeral: !l.role.is_durable_agent(),
                    host: l.role.is_host(),
                    runtime: SessionRuntimeView {
                        auto_resume_pending: l.input.auto_resume_pending,
                        state: l.state,
                        alive: l.state != State::Down,
                        cols: l.cols,
                        rows: l.rows,
                        process_running: l.process_running,
                        last_change: l.last_change,
                        state_since: l.state_since,
                        title: shown_title(l).to_owned(),
                        bell: l.bell,
                        run_id: l.run_id,
                        seq: l.seq,
                    },
                }
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    pub(crate) async fn announce_sessions(&self) {
        let _publishing = self.title_pushes.publishing().await;
        // Before reading the views, so a title committed meanwhile pushes again.
        self.title_pushes.published();
        let sessions = self.views().await;
        self.emit(Event::Sessions { sessions });
    }

    /// Publish the current listed titles of sessions whose title alone moved
    /// (`title_pushes.rs`). Names gone since are skipped: their removal pushes a list.
    /// Both publishers hold `title_pushes.publishing()` from reading rows to emitting.
    pub(crate) async fn announce_titles(&self, names: Vec<String>) {
        if names.is_empty() {
            return;
        }
        let _publishing = self.title_pushes.publishing().await;
        let titles: Vec<SessionTitle> = {
            let live = self.live.read().await;
            names
                .into_iter()
                .filter_map(|name| {
                    let l = live.get(&name)?;
                    Some(SessionTitle {
                        title: shown_title(l).to_owned(),
                        run_id: l.run_id,
                        host: l.role.is_host(),
                        name,
                    })
                })
                .collect()
        };
        #[cfg(test)]
        self.title_pushes.delta_paused().await;
        if !titles.is_empty() {
            self.emit(Event::SessionTitles { titles });
        }
    }
}

/// The listed title: a non-blank label, then the terminal's own title.
pub(super) fn shown_title(l: &Live) -> &str {
    l.cfg
        .label
        .as_deref()
        .filter(|label| !label.trim().is_empty())
        .or_else(|| l.screen.as_ref().map(|s| s.title.as_str()))
        .unwrap_or_default()
}

/// Agent names by stable identity, built once per list so each row's parent is a lookup.
fn parent_index(live: &HashMap<String, Live>) -> HashMap<&str, &str> {
    live.values()
        .filter(|parent| !parent.role.is_host())
        .map(|parent| (parent.cfg.state_id.as_str(), parent.cfg.name.as_str()))
        .collect()
}

/// Presentation follows stable identity too, so a reused name cannot acquire a sidebar child.
fn parent_name(session: &SessionCfg, parents: &HashMap<&str, &str>) -> String {
    if session.parent_id == crate::tasks::HOST {
        crate::tasks::HOST.into()
    } else if !session.parent_id.is_empty() {
        parents
            .get(session.parent_id.as_str())
            .map(|&parent| parent.to_owned())
            .unwrap_or_else(|| format!("{} (unavailable)", session.parent))
    } else {
        String::new()
    }
}

// Advertise command support without scanning private transcripts on every publication.
// The startup owner checks that history still exists when Resume is requested.
fn resume_supported(live: &Live, agent: &str) -> bool {
    live.role.is_durable_agent()
        && !live.cfg.worker
        && super::lifecycle::resume::supports_resume(agent)
}
