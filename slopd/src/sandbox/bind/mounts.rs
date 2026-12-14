//! Build ordered arguments for Bubblewrap mounts, environment, network, and resource limits.

use std::path::Path;

use crate::config::{DnsConfig, Limits, MountMode, NetworkMode};
use crate::sandbox::{
    PANE_TERM, PRIVATE_RESOLVER, ResolvedMount, pane_less_utfchardef, persistent_tmp_path,
    private_resolver_path,
};

use super::access;
use super::policy::{
    daemon_config_binds, private_bind_paths, resolver_target, shared_binds, tmux_socket_bind,
};
use super::{BindContext, EnvArgs, PRIVATE_ADDRESS, PRIVATE_GATEWAY, PRIVATE_NETMASK};

fn push_args(a: &mut Vec<String>, args: &[&str]) {
    a.extend(args.iter().map(|arg| (*arg).to_string()));
}

/// Create the Bubblewrap namespace before bind mounts.
/// Create usr-merge symlinks and the `/proc`, `/dev`, and `/tmp` mounts first.
pub(super) fn push_skeleton(a: &mut Vec<String>, network: NetworkMode) {
    // Clear inherited environment variables before adding sandbox values.
    // Some socket variables point to paths that the sandbox cannot access.
    push_args(
        a,
        &["bwrap", "--die-with-parent", "--unshare-all", "--clearenv"],
    );
    // OpenSSH resolves home paths through passwd rather than HOME. Keep the
    // daemon's numeric identity so those lookups find the mounted user files.
    push_args(a, &["--uid", &nix::unistd::getuid().as_raw().to_string()]);
    push_args(a, &["--gid", &nix::unistd::getgid().as_raw().to_string()]);
    if network != NetworkMode::None {
        push_args(a, &["--share-net"]);
    }

    // The whole host, writable as far as the user's own permissions allow. Access rules
    // then hide, protect or re-expose paths on top of it.
    push_args(a, &["--bind", "/", "/"]);
    // cgroup control files of the user's delegated tree (slopd, tmux, other agents' scopes)
    // are owned by this UID, and the cgroup namespace does not stop writes to them: one
    // `cgroup.kill` would take the daemon down. Agents read stats; limits are applied
    // from outside by the systemd scope. `-try`: a host without cgroupfs has none to protect.
    push_args(a, &["--ro-bind-try", "/sys/fs/cgroup", "/sys/fs/cgroup"]);

    // Bubblewrap applies mounts in argument order. Create these mounts before user binds.
    // A later /tmp mount could hide /tmp/.X11-unix and block X11 access.
    push_args(a, &["--proc", "/proc"]);
    push_args(a, &["--dev", "/dev"]);
    push_args(a, &["--tmpfs", "/tmp"]);
}

/// Apply the access rules, narrowest last. In host network mode, mount the resolver after
/// them so a rule over `/etc` cannot restore a host loopback resolver.
pub(super) fn push_access(a: &mut Vec<String>, bind: &BindContext<'_>) {
    for rule in bind.rules {
        access::push(a, rule, bind.empty_file);
    }
    if bind.network == NetworkMode::Host
        && let Some(resolver) = bind.resolv
    {
        push_resolver(a, resolver);
    }
}

/// Hide the daemon's own state after every host bind that could cover it.
pub(super) fn push_protected(a: &mut Vec<String>, bind: &BindContext<'_>) {
    for rule in access::protected() {
        access::push(a, &rule, bind.empty_file);
    }
}

/// Explicit host capabilities follow workspace and persistent /tmp mounts.
/// Private overlays still apply last and retain their isolation policy.
pub(super) fn push_capability_binds(a: &mut Vec<String>, bind: &BindContext<'_>) {
    // Mount the debug socket after ordinary mounts so another preset's /tmp mount cannot hide it.
    // The guest retains the daemon's UID, which tmux uses in its socket path.
    if bind.tmux
        && let Some(socket) = tmux_socket_bind(crate::tmux::tmux_socket())
    {
        push_args(a, &["--perms", "0700", "--dir", &socket.guest_dir]);
        push_args(a, &["--ro-bind", &socket.source, &socket.target]);
    }
    if bind.daemon_config {
        for path in daemon_config_binds() {
            push_args(a, &["--ro-bind", &path, &path]);
        }
    }
}

/// Persistent `/tmp` overrides workspace mounts that cover `/tmp`; mounts inside it stay.
/// Debug sockets and private-preset mounts are applied afterward.
pub(super) fn push_persistent_tmp(
    a: &mut Vec<String>,
    bind: &BindContext<'_>,
    mounts: &[ResolvedMount],
) -> anyhow::Result<()> {
    if bind.s.persistent_tmp {
        let path = persistent_tmp_path(bind.s)?;
        push_args(a, &["--bind", &path.to_string_lossy(), "/tmp"]);
        // The persistent parent hides earlier rules (sockets), project mounts (a
        // temporary project lives under /tmp) and other /tmp data. Reapply those
        // descendants, before private overlays.
        let under_tmp = |path: &str| {
            Path::new(path) != Path::new("/tmp") && Path::new(path).starts_with("/tmp")
        };
        // Project mounts first: preset paths inside a project (sockets, private
        // overlays) were already more specific than the project directory.
        for mount in mounts.iter().filter(|m| under_tmp(&m.guest_dir)) {
            push_mount(a, mount, bind.empty_file);
        }
        for rule in bind
            .rules
            .iter()
            .filter(|rule| access::below(&rule.path, "/tmp"))
        {
            access::push(a, rule, bind.empty_file);
        }
    }
    Ok(())
}

/// Mount private state, shared credentials, and DNS files after ordinary paths.
pub(super) fn push_private_binds(
    a: &mut Vec<String>,
    bind: &BindContext<'_>,
) -> anyhow::Result<()> {
    // App profiles replace the host's configuration first; private copies may sit inside them.
    for (source, host) in crate::profiles::binds(bind.s, bind.presets, bind.environment)? {
        push_args(a, &["--bind", &source, &host]);
    }

    // Mount private copies after preset and project mounts.
    // Each copy hides earlier mounts at the same target and blocks access to the original.
    for (copy, host) in private_bind_paths(bind.s, bind.presets, bind.environment)? {
        push_args(a, &["--bind", &copy, &host]);
    }

    // Mount shared files inside private copies.
    // Bubblewrap creates the mount point without copying the host file first.
    for path in shared_binds(bind.presets, bind.environment) {
        push_args(a, &["--bind", &path, &path]);
    }

    // In private network mode, mount the resolver last at this target.
    // Preset or project mounts under /etc must not restore a resolver that uses host loopback.
    if bind.network == NetworkMode::Private
        && let Some(resolver) = bind.resolv
    {
        push_resolver(a, resolver);
    }
    Ok(())
}

/// Mount the primary project at its configured path.
/// Apply the resolved project mounts.
pub(super) fn push_mounts(a: &mut Vec<String>, mounts: &[ResolvedMount], empty_file: &str) {
    for m in mounts {
        push_mount(a, m, empty_file);
    }
}

fn push_mount(a: &mut Vec<String>, m: &ResolvedMount, empty_file: &str) {
    match m.mode {
        MountMode::Ro => push_args(a, &["--ro-bind", &m.host_dir, &m.guest_dir]),
        MountMode::Rw | MountMode::Cache => push_args(a, &["--bind", &m.host_dir, &m.guest_dir]),
        MountMode::Hide if Path::new(&m.guest_dir).is_dir() => {
            push_args(a, &["--perms", "0700", "--tmpfs", &m.guest_dir]);
        }
        MountMode::Hide => push_args(a, &["--ro-bind", empty_file, &m.guest_dir]),
    }
}

pub(super) fn push_env(a: &mut Vec<String>, args: EnvArgs<'_>) -> Vec<String> {
    let EnvArgs {
        cfg,
        home,
        s,
        p,
        mounts,
        presets,
        agent_shell,
        environment,
    } = args;
    push_args(a, &["--setenv", "HOME", home]);
    push_args(a, &["--setenv", "SLOPWORLD_SESSION", &s.name]);
    push_args(a, &["--setenv", "SLOPWORLD_PROJECT", &p.name]);
    if !s.task_id.trim().is_empty() {
        push_args(a, &["--setenv", "SLOPWORLD_TASK_ID", &s.task_id]);
    }
    let cwd = mounts.first().map(|m| m.guest_dir.as_str()).unwrap_or("/");
    push_args(a, &["--chdir", cwd]);

    // Set terminal values explicitly because slopd does not inherit them from a terminal.
    push_args(a, &["--setenv", "TERM", PANE_TERM]);
    push_args(a, &["--setenv", "COLORTERM", "truecolor"]);
    push_args(a, &["--setenv", "LESSUTFCHARDEF", &pane_less_utfchardef()]);

    // Every value from here on can be secret, so bwrap reads it from the launch secrets
    // descriptor at this position; the order below is still the precedence order.
    push_args(a, &["--args", crate::sandbox::SECRET_ARGS_FD]);
    let mut d = Vec::new();

    // Inherit slopd's environment except what the launch sets itself and what presets hide.
    for (k, v) in environment.text_vars() {
        if super::inherits(k, presets) {
            push_args(&mut d, &["--setenv", k, v]);
        }
    }

    // Apply preset values after inherited values so presets take precedence.
    for pr in presets {
        for (k, v) in &pr.setenv {
            push_args(&mut d, &["--setenv", k.as_str(), v.as_str()]);
        }
    }

    // Give agent CLIs their configured shell, not the daemon's login shell.
    // Apply it after host and preset values so it takes precedence.
    // Use an absolute path because Codex rejects a bare name and falls back to the account shell.
    // Shell errands still use `[defaults] shell`.
    push_args(&mut d, &["--setenv", "SHELL", agent_shell]);

    if let Some(token) = s.daemon_token.as_deref() {
        // Set the agent token after preset values so a preset cannot replace it with the root token.
        // This also removes the need to mount endpoints/local.toml, which contains the root token.
        let url = crate::endpoint::url_for(&cfg.daemon.bind);
        push_args(&mut d, &["--setenv", "SLOPD_URL", &url]);
        push_args(&mut d, &["--setenv", "SLOPD_TOKEN", token]);
    }
    d
}

/// Directories that hold only a resolver service's own files. A generated resolver bound
/// into one of them gets a tmpfs over the directory first, so the service's atomic rewrite
/// (temp file + rename) lands in a directory the sandbox no longer sees. A single-file bind
/// on the host file would be detached by that rename in every running sandbox (SW-257).
/// Any other parent (`/etc`, `/run`) cannot be covered and keeps the file bind.
const RESOLVER_DIRS: &[&str] = &[
    "/run/systemd/resolve",
    "/run/NetworkManager",
    "/run/resolvconf",
];

/// A file in a resolver service's own directory, which that service replaces by rename.
pub(crate) fn resolver_service_file(path: &Path) -> bool {
    path.parent()
        .and_then(Path::to_str)
        .is_some_and(|parent| RESOLVER_DIRS.contains(&parent))
}

/// The resolver file a launch mounts, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ResolverBind {
    pub(super) source: String,
    pub(super) target: String,
    /// A resolver-owned directory replaced by an empty tmpfs before the bind.
    pub(super) cover: Option<String>,
}

pub(super) fn push_resolver(a: &mut Vec<String>, resolver: &ResolverBind) {
    if let Some(cover) = &resolver.cover {
        push_args(a, &["--tmpfs", cover]);
    }
    push_args(a, &["--ro-bind", &resolver.source, &resolver.target]);
}

/// The host's `/etc/resolv.conf` often points to a file in `/run`, which the sandbox does not mount.
/// Use the systemd-resolved stub when available so split-DNS routing works.
pub(super) fn resolver_bind(
    network: NetworkMode,
    dns: &DnsConfig,
    state_id: &str,
) -> Option<ResolverBind> {
    resolver_bind_to(network, dns, state_id, resolver_target())
}

pub(super) fn resolver_bind_to(
    network: NetworkMode,
    dns: &DnsConfig,
    state_id: &str,
    target: Option<String>,
) -> Option<ResolverBind> {
    let target = target.unwrap_or_else(|| "/etc/resolv.conf".into());
    let generated = || {
        let source = private_resolver_path(state_id)
            .ok()?
            .to_string_lossy()
            .into_owned();
        let target_path = Path::new(&target);
        let cover = resolver_service_file(target_path)
            .then(|| target_path.parent()?.to_str().map(str::to_owned))
            .flatten();
        Some(ResolverBind {
            source,
            target: target.clone(),
            cover,
        })
    };
    match (network, dns) {
        // The host's own stub: nothing generated to protect, and covering the directory
        // would hide resolved's varlink socket from nss-resolve in host mode.
        (NetworkMode::Host, DnsConfig::Resolved) => {
            let stub = "/run/systemd/resolve/stub-resolv.conf";
            let source = if Path::new(stub).exists() {
                stub.to_string()
            } else {
                target.clone()
            };
            Some(ResolverBind {
                source,
                target,
                cover: None,
            })
        }
        (NetworkMode::Host, DnsConfig::Servers { .. }) | (NetworkMode::Private, _) => generated(),
        _ => None,
    }
}

/// For private networking, run `pasta` before `bwrap`.
pub(super) fn pasta_prefix(dns: &DnsConfig, bind: &str, network: NetworkMode) -> Vec<String> {
    if network != NetworkMode::Private {
        return Vec::new();
    }
    pasta_prefix_args(dns, bind)
}

/// Start the scope before pasta, bwrap, and the agent so resource limits apply to all three.
pub(super) fn scope_prefix(limits: &Limits) -> Vec<String> {
    if limits.is_empty() {
        return Vec::new();
    }
    scope_prefix_args(limits)
}

fn scope_prefix_args(limits: &Limits) -> Vec<String> {
    let mut out = vec![
        "systemd-run".into(),
        "--user".into(),
        "--scope".into(),
        // A per-launch identity lets inspection distinguish this scope from tmux's cgroup.
        format!("--unit=slopworld-{}.scope", uuid::Uuid::new_v4()),
        "--quiet".into(),
        "--collect".into(),
        // The kernel already killed the process over the limit (usually a build); the
        // default policy would then stop the whole scope, agent CLI and pane included.
        "--property".into(),
        "OOMPolicy=continue".into(),
    ];
    let mut prop = |k: &str, v: String| {
        out.push("--property".into());
        out.push(format!("{k}={v}"));
    };
    if let Some(mb) = limits.memory_mb {
        prop("MemoryMax", format!("{mb}M"));
    }
    if let Some(pids) = limits.pids {
        prop("TasksMax", pids.to_string());
    }
    if let Some(nofile) = limits.nofile {
        prop("LimitNOFILE", nofile.to_string());
    }
    if let Some(cpu) = limits.cpu_pct {
        prop("CPUQuota", format!("{cpu}%"));
    }
    out.push("--".into());
    out
}

fn pasta_prefix_args(dns: &DnsConfig, bind: &str) -> Vec<String> {
    let mut out = vec![
        "pasta".into(),
        "--foreground".into(),
        "--quiet".into(),
        "--config-net".into(),
        "--no-map-gw".into(),
        "--ipv4-only".into(),
        "--tcp-ports".into(),
        "none".into(),
        "--udp-ports".into(),
        "none".into(),
        "--udp-ns".into(),
        "none".into(),
        "--address".into(),
        PRIVATE_ADDRESS.into(),
        "--netmask".into(),
        PRIVATE_NETMASK.into(),
        "--gateway".into(),
        PRIVATE_GATEWAY.into(),
        "--dns-forward".into(),
        PRIVATE_RESOLVER.into(),
    ];
    // Forward only the daemon TCP port into the private namespace when the
    // daemon listens on 127.0.0.1 (or all IPv4 interfaces). A broad host
    // loopback mapping would also expose unrelated host services.
    let daemon_port = bind
        .parse::<std::net::SocketAddr>()
        .ok()
        .and_then(|addr| match addr {
            std::net::SocketAddr::V4(addr)
                if *addr.ip() == std::net::Ipv4Addr::LOCALHOST || addr.ip().is_unspecified() =>
            {
                Some(addr.port().to_string())
            }
            _ => None,
        })
        .unwrap_or_else(|| "none".into());
    out.push("--tcp-ns".into());
    out.push(daemon_port);
    for server in crate::sandbox::dns_servers(dns) {
        out.push("--dns-host".into());
        out.push(server);
    }
    out.push("--".into());
    out
}
