//! Resolve launch configuration and project mounts. Bind owns argument construction;
//! state owns storage lifetime, and host owns unsandboxed command behavior.

mod bind;
pub(crate) mod cache;
mod codex;
mod host;
pub(crate) mod images;
mod mount_args;
mod network;
mod observe;
mod paths;
mod pins;
mod plan;
mod seed;
pub(crate) use seed::copy_tree;
mod state;

use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};

use crate::config::{Config, MountMode, ProjectCfg, SessionCfg, expand, mount_target};
use crate::presets::{SandboxPreset, Table};

pub use host::{host_argv, host_session_name, is_shell_command, shell_split};
#[cfg(test)]
use host::{host_command, host_shell, session_name_for};
pub(crate) use network::{dns_servers, private_resolver_path};
pub(crate) use observe::inspect_session;
pub(crate) use paths::host_tmux_dir;
pub use paths::{refused, validate_preset, validate_preset_name};
pub(crate) use plan::{LaunchPlan, LaunchSecrets, PlanView, SECRET_ARGS_FD, discard_launch_args};
pub(crate) use plan::{sanitize_diagnostic, sanitize_process_argv, shell_quote};
pub use state::StoredState;
#[cfg(test)]
use state::direct_child;
pub(crate) use state::{
    Detached, detach_expired_trash, detach_stored_state, detach_trash, empty_file_path,
    finish_restored_state, leftover_detachments, measure_stored_entry, persistent_tmp_path,
    prepare_empty_file, private_path, remove_ephemeral_state, remove_in_background,
    restore_stored_state, restore_trashed_state, retained_state_identities,
    rollback_restored_state, state_dir, state_root, stored_states, trash_state, trashed_session,
};
#[cfg(test)]
pub(crate) use state::{detached_entry_count, hold_background_removals};

const PANE_TERM: &str = "tmux-256color";
// less deletes emoji components by default. Keep them in pane output so the
// terminal can match complete Noto sprite keys. Definitions must stay sorted.
const PANE_LESS_UTFCHARDEF: &str = "200D:c,20E3:c,FE00-FE0F:c,1F3FB-1F3FF:c,1F9B0-1F9B3:c,E0030-E0039:c,E0061-E007A:c,E007F:c,E0100-E01EF:c";
const PRIVATE_RESOLVER: &str = "192.0.2.1";

fn pane_less_utfchardef() -> String {
    std::env::var("LESSUTFCHARDEF").unwrap_or_else(|_| PANE_LESS_UTFCHARDEF.into())
}

pub(crate) struct ResolvedMount {
    pub host_dir: String,
    pub guest_dir: String,
    pub mode: MountMode,
}

/// Capture desktop readiness at each launch, before selecting sockets or forwarding variables.
/// `worktrees` is the worktree store's snapshot: other projects' registered checkouts
/// are hidden with their projects.
pub(crate) async fn prepare_launch(
    cfg: &Config,
    s: &SessionCfg,
    p: &ProjectCfg,
    worktrees: crate::worktrees::Store,
) -> Result<LaunchPlan> {
    prepare_launch_in(cfg, s, p, crate::presets::table(), worktrees).await
}

/// [`prepare_launch`] with the preset catalog to resolve names in.
pub(crate) async fn prepare_launch_in(
    cfg: &Config,
    s: &SessionCfg,
    p: &ProjectCfg,
    table: std::sync::Arc<crate::presets::Table>,
    worktrees: crate::worktrees::Store,
) -> Result<LaunchPlan> {
    let environment = crate::desktop::Environment::current().await;
    // Seeding copies host trees and paths are checked on disk: keep it off async workers.
    let (cfg, s, p) = (cfg.clone(), s.clone(), p.clone());
    tokio::task::spawn_blocking(move || {
        prepare_launch_blocking(&cfg, &s, &p, &table, &worktrees, &environment)
    })
    .await
    .context("launch preparation task failed")?
}

/// Where the project of a selected worktree keeps its worktrees. Read from the configured
/// project: the resolved one names the checkout as its directory.
pub(crate) fn worktree_root(cfg: &Config, selected: &ProjectCfg) -> Option<std::path::PathBuf> {
    selected.worktree_repository.as_ref()?;
    cfg.project(&selected.name)
        .map(crate::worktrees::project_root)
}

fn prepare_launch_blocking(
    cfg: &Config,
    s: &SessionCfg,
    p: &ProjectCfg,
    table: &crate::presets::Table,
    worktrees: &crate::worktrees::Store,
    environment: &crate::desktop::Environment,
) -> Result<LaunchPlan> {
    let presets = presets_with_environment(cfg, s, p, table, environment)?;
    network::prepare(cfg, s, p, &presets, environment)?;
    // Delivery refuses to type into Claude's trust question; this keeps it from appearing.
    if let Err(error) = crate::profiles::trust_folder(
        s,
        &presets,
        environment,
        &p.directory(),
        worktree_root(cfg, p).as_deref(),
    ) {
        tracing::warn!(session = %s.name, "could not record folder trust in the Claude profile: {error:#}");
    }
    let plan = build_plan(cfg, s, p, &presets, worktrees, environment)?;
    prepare_empty_file(s)?;
    Ok(plan)
}

/// Build the command from the same validated presets used to prepare its resources.
/// The returned plan contains raw values. Do not expose it outside the daemon.
pub(crate) fn build_plan(
    cfg: &Config,
    s: &SessionCfg,
    p: &ProjectCfg,
    presets: &[&SandboxPreset],
    worktrees: &crate::worktrees::Store,
    environment: &crate::desktop::Environment,
) -> Result<LaunchPlan> {
    crate::config::validate_project_names(&cfg.projects)?;
    crate::config::project_name_component(&p.name)?;
    crate::config::state_id_component(&s.state_id)?;
    let network = cfg.network_of(s, p);
    let dns = cfg.dns_of(s, p);
    let agent_shell = agent_shell_path(cfg)?;
    let shared_memory = crate::profiles::has_project_memory(s, p, presets, environment)?;
    let mut agent_argv = shell_split(&cfg.command_for_launch(s, shared_memory))?;
    anyhow::ensure!(
        agent_argv.first().is_some_and(|arg| !arg.is_empty()),
        "agent command has no executable"
    );
    let dir = p.directory();
    if s.worker {
        codex::trust_workspace(&mut agent_argv, &dir);
    }
    let home = dirs::home_dir()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/root".into());
    let mounts = resolve_mounts(cfg, p, &dir, presets, environment)?;

    bind::assemble_plan(bind::BuildArgs {
        cfg,
        s,
        p,
        network,
        dns: &dns,
        agent_shell: &agent_shell,
        agent_argv,
        presets,
        home: &home,
        mounts: &mounts,
        worktrees,
        environment,
    })
}

/// The session a check sandbox launches as: a worker (so no host control or daemon
/// credential), a standalone command line (so no agent app's presets or private state),
/// and no network unless the check asks for the private one. `state_id` names the private
/// state checks reuse between runs.
pub(crate) fn check_session(
    p: &ProjectCfg,
    state_id: &str,
    command: &str,
    network: bool,
) -> SessionCfg {
    SessionCfg {
        name: format!("check {state_id}"),
        state_id: state_id.to_owned(),
        project: p.name.clone(),
        worker: true,
        cmd: Some(command.to_owned()),
        daemon_token: None,
        network: if network {
            crate::config::NetworkMode::Private
        } else {
            crate::config::NetworkMode::None
        },
        ..SessionCfg::default()
    }
}

/// A headless check (`checks/`): the project's presets and mounts with the worktree
/// read-write, Git metadata read-only, no daemon credential and no network unless asked.
/// `p` is the project resolved to the worktree. The plan holds raw values.
pub(crate) async fn prepare_check(
    cfg: &Config,
    p: &ProjectCfg,
    worktrees: crate::worktrees::Store,
    session: SessionCfg,
) -> Result<LaunchPlan> {
    let environment = crate::desktop::Environment::current().await;
    let table = crate::presets::table();
    let (cfg, p) = (cfg.clone(), p.clone());
    tokio::task::spawn_blocking(move || {
        let presets = presets_with_environment(&cfg, &session, &p, &table, &environment)?;
        network::prepare(&cfg, &session, &p, &presets, &environment)?;
        let plan = build_check_plan(&cfg, &session, &p, &presets, &worktrees, &environment)?;
        prepare_empty_file(&session)?;
        Ok(plan)
    })
    .await
    .context("check preparation task failed")?
}

/// [`build_plan`] for a check: `sh -c COMMAND`, with the Git metadata mounts read-only so
/// a check cannot move refs or rewrite the index.
pub(crate) fn build_check_plan(
    cfg: &Config,
    s: &SessionCfg,
    p: &ProjectCfg,
    presets: &[&SandboxPreset],
    worktrees: &crate::worktrees::Store,
    environment: &crate::desktop::Environment,
) -> Result<LaunchPlan> {
    crate::config::project_name_component(&p.name)?;
    crate::config::state_id_component(&s.state_id)?;
    anyhow::ensure!(
        s.worker && s.daemon_token.is_none(),
        "a check runs without credentials"
    );
    let command = s.cmd.clone().unwrap_or_default();
    anyhow::ensure!(!command.trim().is_empty(), "the check has no command");
    let dns = cfg.dns_of(s, p);
    let agent_shell = agent_shell_path(cfg)?;
    let dir = p.directory();
    let home = dirs::home_dir()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/root".into());
    let mut mounts = resolve_mounts(cfg, p, &dir, presets, environment)?;
    let metadata: Vec<String> = crate::worktrees::validated_metadata_paths(
        Path::new(&dir),
        p.worktree_repository.as_deref(),
    )?
    .into_iter()
    .map(|path| path.to_string_lossy().into_owned())
    .collect();
    for mount in mounts.iter_mut().skip(1) {
        if metadata.contains(&mount.host_dir) {
            mount.mode = MountMode::Ro;
        }
    }
    bind::assemble_plan(bind::BuildArgs {
        cfg,
        s,
        p,
        network: cfg.network_of(s, p),
        dns: &dns,
        agent_shell: &agent_shell,
        agent_argv: vec!["/bin/sh".into(), "-c".into(), command],
        presets,
        home: &home,
        mounts: &mounts,
        worktrees,
        environment,
    })
}

/// Private overlays protect a containing project at its original path.
/// An alias or a project inside private state could expose the original files at another path.
fn check_primary_source(
    p: &ProjectCfg,
    dir: &str,
    presets: &[&SandboxPreset],
    environment: &crate::desktop::Environment,
) -> Result<()> {
    for private in presets.iter().flat_map(|preset| &preset.private) {
        let private = environment.expand(private);
        if !private.is_empty()
            && paths::overlaps(dir, &private)
            && !Path::new(&private).starts_with(Path::new(dir))
        {
            bail!(
                "project {} primary source {} exposes private preset state {}",
                p.name,
                dir,
                private
            );
        }
    }
    Ok(())
}

fn resolve_mounts(
    cfg: &Config,
    p: &ProjectCfg,
    dir: &str,
    presets: &[&SandboxPreset],
    environment: &crate::desktop::Environment,
) -> Result<Vec<ResolvedMount>> {
    check_primary_source(p, dir, presets, environment)?;
    let mut mounts = vec![ResolvedMount {
        host_dir: dir.to_owned(),
        // Preserve the configured project path inside the sandbox.
        // Tools can use this exact path for trust decisions, cache keys, and diagnostics.
        guest_dir: dir.to_owned(),
        mode: MountMode::Rw,
    }];
    for metadata in crate::worktrees::validated_metadata_paths(
        Path::new(&dir),
        p.worktree_repository.as_deref(),
    )? {
        let metadata = metadata.to_string_lossy().into_owned();
        for private in presets.iter().flat_map(|preset| &preset.private) {
            let private = environment.expand(private);
            if !private.is_empty() && paths::overlaps(&metadata, &private) {
                bail!("Git metadata exposes private preset state {private}");
            }
        }
        mounts.push(ResolvedMount {
            host_dir: metadata.clone(),
            guest_dir: metadata,
            mode: MountMode::Rw,
        });
    }
    crate::config::validate_mount_paths(p)?;
    for m in &p.mounts {
        if m.mode == MountMode::Hide {
            mounts.extend(hidden_mount(p, m));
            continue;
        }
        let relative_cache = m.mode == MountMode::Cache && cache::relative(m);
        let source = if m.mode == MountMode::Cache {
            let owner = cfg.project(&p.name).unwrap_or(p);
            let source = cache::validate(owner, m)?;
            if paths::overlaps(&source.to_string_lossy(), dir) {
                bail!("cache source must be outside the selected worktree");
            }
            source.to_string_lossy().into_owned()
        } else {
            expand(&m.from)
        };
        let target = mount_target(p, &m.to);
        for private in presets.iter().flat_map(|preset| &preset.private) {
            let private = environment.expand(private);
            if Path::new(&target) != Path::new(&dir)
                && !private.is_empty()
                && paths::overlaps(&source, &private)
            {
                anyhow::bail!(
                    "project {} mount source {} exposes private preset state {}",
                    p.name,
                    source,
                    private
                );
            }
        }
        if m.mode == MountMode::Cache {
            if relative_cache {
                let owner = cfg.project(&p.name).unwrap_or(p);
                cache::require_links(owner, Path::new(&dir))?;
            } else {
                cache::pin_managed(m, Path::new(&source))?;
                std::fs::create_dir_all(&source)?;
            }
            cache::pin_managed(m, Path::new(&source))?;
            if !Path::new(&source).is_dir() {
                bail!("cache source must be a directory");
            }
        }
        if !Path::new(&source).exists() {
            anyhow::bail!("project {} mount source does not exist: {}", p.name, source);
        }
        if relative_cache {
            mounts.push(ResolvedMount {
                host_dir: source.clone(),
                guest_dir: source,
                mode: MountMode::Cache,
            });
        } else if Path::new(&target) == Path::new(&dir) {
            if let Some(mount) = mounts.first_mut() {
                mount.mode = m.mode;
            }
        } else {
            mounts.push(ResolvedMount {
                host_dir: source,
                guest_dir: target,
                mode: m.mode,
            });
        }
    }

    Ok(mounts)
}

/// Nothing to hide yet: a path created later stays visible until the agent restarts.
fn hidden_mount(p: &ProjectCfg, m: &crate::config::Mount) -> Option<ResolvedMount> {
    let target = mount_target(p, &m.to);
    Path::new(&target).exists().then(|| ResolvedMount {
        host_dir: target.clone(),
        guest_dir: target,
        mode: MountMode::Hide,
    })
}

/// Resolve the configured agent shell to an absolute executable path for agent CLIs.
/// Codex accepts `$SHELL` only if it identifies an executable file.
/// A preset name such as `bash` makes Codex use the account's passwd shell instead.
pub(crate) fn agent_shell_path(cfg: &Config) -> Result<String> {
    resolve_agent_shell(
        cfg.defaults.agent_shell.trim(),
        &crate::presets::table(),
        crate::shells::listed_path,
    )
}

fn resolve_agent_shell(
    configured: &str,
    table: &Table,
    listed_path: impl FnOnce(&str) -> Option<String>,
) -> Result<String> {
    if configured.is_empty() {
        bail!("agent shell is empty");
    }

    let command = if let Some(preset) = table.command(configured) {
        if preset.kind != crate::presets::CommandKind::Shell {
            bail!("agent shell preset {configured:?} is not a shell command");
        }
        preset.cmd.trim().to_string()
    } else if let Some(path) = listed_path(configured) {
        return Ok(path);
    } else {
        configured.to_string()
    };
    let executable = shell_split(&command)?
        .into_iter()
        .find(|arg| !arg.is_empty())
        .ok_or_else(|| anyhow::anyhow!("agent shell {configured:?} has no executable"))?;
    let path = Path::new(&executable);
    if path.is_absolute() {
        if crate::runtime::is_executable(path) {
            return Ok(executable);
        }
        bail!("agent shell {configured:?} executable {executable:?} is missing or not executable");
    }
    if executable.contains('/') {
        bail!(
            "agent shell {configured:?} must name an executable or an absolute path, got {executable:?}"
        );
    }

    for directory in std::env::var_os("PATH")
        .as_deref()
        .into_iter()
        .flat_map(std::env::split_paths)
    {
        let candidate = directory.join(&executable);
        if candidate.is_absolute() && crate::runtime::is_executable(&candidate) {
            return Ok(candidate.to_string_lossy().into_owned());
        }
    }

    bail!(
        "The daemon PATH does not contain executable {executable:?} for agent shell {configured:?}."
    )
}

/// Resolve selected presets and fail explicitly for missing or invalid definitions.
pub(crate) fn presets_for<'a>(
    cfg: &Config,
    s: &SessionCfg,
    p: &ProjectCfg,
    t: &'a Table,
) -> Result<Vec<&'a SandboxPreset>> {
    presets_with_environment(cfg, s, p, t, &crate::desktop::Environment::inherited())
}

pub(crate) fn presets_with_environment<'a>(
    cfg: &Config,
    s: &SessionCfg,
    p: &ProjectCfg,
    t: &'a Table,
    environment: &crate::desktop::Environment,
) -> Result<Vec<&'a SandboxPreset>> {
    let mut resolved = Vec::new();
    for name in cfg.sandbox_in(s, t) {
        let preset = t.sandbox(&name).ok_or_else(|| {
            anyhow!(
                "session {:?} in project {:?} names unknown sandbox preset {name:?}",
                s.name,
                p.name
            )
        })?;
        paths::validate_name_with_environment(&name, t, environment).map_err(|error| {
            anyhow!(
                "session {:?} in project {:?} names invalid sandbox preset {name:?}: {error:#}",
                s.name,
                p.name
            )
        })?;
        resolved.push(preset);
    }
    paths::validate_private_roots(
        resolved.iter().flat_map(|preset| &preset.private),
        environment,
    )?;
    Ok(resolved)
}

// host.rs owns host-terminal behavior and shell argument parsing.
// These imports preserve the sandbox interface and its existing test imports.

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
#[cfg(test)]
pub(crate) use tests::{build_argv, build_argv_in};
