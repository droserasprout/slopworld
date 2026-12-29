//! Coordinate launch sections; mount ordering belongs to mounts, host-path policy to policy.

use anyhow::Result;

use crate::config::{Config, DnsConfig, NetworkMode, ProjectCfg, SessionCfg};
use crate::presets::SandboxPreset;

use super::ResolvedMount;
use super::{LaunchPlan, LaunchSecrets};

pub(crate) mod access;
mod mounts;
mod policy;
#[cfg(test)]
use policy::{paths, resolver_target, shared_binds};

pub(super) use mounts::resolver_service_file;

/// Host variables a sandbox never inherits: the launch sets them itself, they describe
/// slopd's own service, shell or terminal, or they carry its credentials.
const NOT_INHERITED: &[&str] = &[
    "HOME",
    "SHELL",
    "TERM",
    "COLORTERM",
    "TERM_PROGRAM",
    "TERM_PROGRAM_VERSION",
    "LESSUTFCHARDEF",
    "SLOPD_URL",
    "SLOPD_TOKEN",
    "PWD",
    "OLDPWD",
    "SHLVL",
    "_",
    "TMUX",
    "TMUX_PANE",
    "NOTIFY_SOCKET",
    "LISTEN_PID",
    "LISTEN_FDS",
    "LISTEN_FDNAMES",
    "INVOCATION_ID",
    "JOURNAL_STREAM",
    "MANAGERPID",
    "MANAGERPIDFDID",
    "SYSTEMD_EXEC_PID",
    "WATCHDOG_PID",
    "WATCHDOG_USEC",
    "MEMORY_PRESSURE_WATCH",
    "MEMORY_PRESSURE_WRITE",
    "CREDENTIALS_DIRECTORY",
    "RUNTIME_DIRECTORY",
    "STATE_DIRECTORY",
    "CACHE_DIRECTORY",
    "LOGS_DIRECTORY",
    "CONFIGURATION_DIRECTORY",
];

/// Whether the sandbox inherits a host variable. Presets apply in order, so a later
/// preset's `env` re-exposes what an earlier one's `hide_env` hid, as for paths.
pub(crate) fn inherits(name: &str, presets: &[&SandboxPreset]) -> bool {
    if NOT_INHERITED.contains(&name) || name.starts_with("SLOPWORLD_") {
        return false;
    }
    let mut visible = true;
    for preset in presets {
        if preset
            .hide_env
            .iter()
            .any(|pattern| env_matches(pattern, name))
        {
            visible = false;
        }
        if preset.env.iter().any(|pattern| env_matches(pattern, name)) {
            visible = true;
        }
    }
    visible
}

/// A variable name pattern where `*` matches any run of characters.
pub(crate) fn env_matches(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = name.strip_prefix(first) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else {
        return rest.is_empty();
    };
    for part in middle {
        match rest.split_once(part) {
            Some((_, after)) => rest = after,
            None => return false,
        }
    }
    rest.len() >= last.len() && rest.ends_with(last)
}

// Private networking uses a separate address range from the host LAN.
// pasta forwards DNS from this synthetic gateway to the host resolver.
// The resolv.conf mount prevents the guest from using a host loopback resolver address.
const PRIVATE_ADDRESS: &str = "192.0.2.2";
const PRIVATE_NETMASK: &str = "24";
const PRIVATE_GATEWAY: &str = "192.0.2.1";
pub(super) struct BuildArgs<'a> {
    pub(super) cfg: &'a Config,
    pub(super) s: &'a SessionCfg,
    pub(super) p: &'a ProjectCfg,
    pub(super) network: NetworkMode,
    pub(super) dns: &'a DnsConfig,
    pub(super) agent_shell: &'a str,
    pub(super) agent_argv: Vec<String>,
    pub(super) presets: &'a [&'a SandboxPreset],
    pub(super) home: &'a str,
    pub(super) mounts: &'a [ResolvedMount],
    /// Registered worktrees of every project; other projects' ones are hidden.
    pub(super) worktrees: &'a crate::worktrees::Store,
    pub(super) environment: &'a crate::desktop::Environment,
}

struct BindContext<'a> {
    s: &'a SessionCfg,
    p: &'a ProjectCfg,
    presets: &'a [&'a SandboxPreset],
    /// Resolved access rules, narrowest last.
    rules: &'a [access::Rule],
    /// A daemon-owned empty file bound over hidden files.
    empty_file: &'a str,
    network: NetworkMode,
    resolv: Option<&'a mounts::ResolverBind>,
    tmux: bool,
    daemon_config: bool,
    /// The launch's desktop snapshot: every preset path expands with it.
    environment: &'a crate::desktop::Environment,
}

pub(super) fn assemble_plan(args: BuildArgs<'_>) -> Result<LaunchPlan> {
    let BuildArgs {
        cfg,
        s,
        p,
        network,
        dns,
        agent_shell,
        agent_argv,
        presets,
        home,
        mounts,
        worktrees,
        environment: host_environment,
    } = args;
    let rules = access_rules(cfg, p, presets, worktrees, mounts, host_environment)?;
    // Host control: slopd's tmux server runs host commands and types into every pane, and
    // the config and endpoint files carry the root token. A worker can still be given
    // presets that ask for them; its task credential must remain its only daemon access.
    let host_control = !s.worker;
    let tmux = host_control && presets.iter().any(|pr| pr.tmux);
    let daemon_config = host_control && presets.iter().any(|pr| pr.daemon_config);

    let empty_file = super::empty_file_path(s)?.to_string_lossy().into_owned();

    let resolv = mounts::resolver_bind(network, dns, &s.state_id);
    let bind = BindContext {
        s,
        p,
        presets,
        rules: &rules,
        empty_file: &empty_file,
        network,
        resolv: resolv.as_ref(),
        tmux,
        daemon_config,
        environment: host_environment,
    };

    let mut bwrap = Vec::new();
    let mut mounts_args = Vec::new();
    let mut environment = Vec::new();
    mounts::push_skeleton(&mut bwrap, network);
    mounts::push_access(&mut mounts_args, &bind);
    mounts::push_mounts(&mut mounts_args, mounts, &empty_file);
    mounts::push_persistent_tmp(&mut mounts_args, &bind, mounts)?;
    mounts::push_protected(&mut mounts_args, &bind);
    mounts::push_capability_binds(&mut mounts_args, &bind);
    mounts::push_private_binds(&mut mounts_args, &bind)?;
    let images = super::images::directory(s)?;
    mounts_args.extend([
        "--ro-bind".into(),
        images.to_string_lossy().into_owned(),
        super::images::GUEST.into(),
    ]);
    // PID namespace ownership is a launcher invariant, even for old template
    // snapshots that bind the host's /proc. Restore it after every overlay.
    mounts_args.extend(["--proc".into(), "/proc".into()]);
    // Likewise the read-only cgroup tree: a preset that binds `/sys` writable must not
    // bring back the control files the skeleton protected.
    mounts_args.extend([
        "--ro-bind-try".into(),
        "/sys/fs/cgroup".into(),
        "/sys/fs/cgroup".into(),
    ]);
    let cwd = mounts.first().map_or("/", |mount| mount.guest_dir.as_str());
    let descriptor = mounts::push_env(
        &mut environment,
        EnvArgs {
            cfg,
            home,
            s,
            p,
            cwd,
            presets,
            agent_shell,
            environment: host_environment,
        },
    );

    // The environment always passes `--args`, so every sandbox launch has a descriptor.
    let secrets = Some(LaunchSecrets {
        prompt: None,
        path: super::plan::launch_args_path(s)?,
        args: descriptor,
    });

    let pasta = mounts::pasta_prefix(dns, &cfg.daemon.bind, network);
    let limits = mounts::scope_prefix(&cfg.limits_of(s, p));
    Ok(LaunchPlan {
        secrets,
        session: s.name.clone(),
        limits,
        pasta,
        bwrap,
        cwd: cwd.into(),
        environment,
        mounts: mounts_args,
        command: agent_argv,
        known_secrets: [
            cfg.daemon.token.clone(),
            s.daemon_token.clone().unwrap_or_default(),
        ]
        .into_iter()
        .filter(|secret| !secret.is_empty())
        .collect(),
    })
}

/// Resolve preset paths and other projects into access rules, narrowest last.
fn access_rules(
    cfg: &Config,
    p: &ProjectCfg,
    presets: &[&SandboxPreset],
    worktrees: &crate::worktrees::Store,
    mounts: &[ResolvedMount],
    environment: &crate::desktop::Environment,
) -> Result<Vec<access::Rule>> {
    let requested: Vec<_> = presets
        .iter()
        .flat_map(|preset| policy::preset_access(preset, environment))
        .collect();
    policy::validate_private_sources(
        presets,
        requested
            .iter()
            .filter(|(_, mode)| *mode != access::Access::Hide)
            .map(|(path, _)| path),
        environment,
    )?;
    let other_projects = access::other_projects(
        cfg,
        worktrees,
        &p.id,
        p.worktree_repository.as_deref(),
        mounts,
    );
    Ok(access::resolve(
        // Presets come later, so one that grants a runtime socket still exposes it.
        std::iter::once(access::user_runtime_dir())
            .chain(other_projects)
            .map(|path| (path, access::Access::Hide))
            .chain(
                requested
                    .into_iter()
                    .map(|(path, mode)| (path.into(), mode)),
            ),
    ))
}

/// Define the complete environment after all mounts.
/// The sandbox starts with --clearenv. Select required host variables explicitly.
/// Literal preset values take precedence.
#[derive(Clone, Copy)]
struct EnvArgs<'a> {
    cfg: &'a Config,
    home: &'a str,
    s: &'a SessionCfg,
    p: &'a ProjectCfg,
    cwd: &'a str,
    presets: &'a [&'a SandboxPreset],
    agent_shell: &'a str,
    environment: &'a crate::desktop::Environment,
}

#[cfg(test)]
mod tests;
