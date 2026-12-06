//! Build ordered arguments for Bubblewrap mounts, environment, network, and resource limits.

use std::path::Path;

use crate::config::{DnsConfig, Limits, MountMode, NetworkMode};
use crate::sandbox::{
    PANE_TERM, PRIVATE_RESOLVER, ResolvedMount, pane_less_utfchardef, persistent_tmp_path,
    private_resolver_path,
};

use super::policy::{
    daemon_config_binds, private_bind_paths, resolver_target, shared_binds, tmux_socket_bind,
};
use super::{BASE_ENV, BindContext, EnvArgs, PRIVATE_ADDRESS, PRIVATE_GATEWAY, PRIVATE_NETMASK};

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

    // Recreate the host's library and executable paths inside the namespace.
    // Read the paths from the host because usr-merge layouts differ between systems.
    // The sandbox runs on the same system as slopd and needs the same layout.
    for link in ["/lib", "/lib64", "/bin", "/sbin"] {
        match std::fs::symlink_metadata(link) {
            Ok(meta) if meta.file_type().is_symlink() => {
                if let Ok(target) = std::fs::read_link(link) {
                    a.push("--symlink".to_string());
                    a.push(target.to_string_lossy().into_owned());
                    a.push(link.to_string());
                }
            }
            // If this system does not use usr-merge, bind the real directory.
            Ok(meta) if meta.is_dir() => push_args(a, &["--ro-bind", link, link]),
            // Skip paths that do not exist, such as `/lib64` on arm64.
            _ => {}
        }
    }

    // Bubblewrap applies mounts in argument order. Create these mounts before user binds.
    // A later /tmp mount could hide /tmp/.X11-unix and block X11 access.
    push_args(a, &["--proc", "/proc"]);
    push_args(a, &["--dev", "/dev"]);
    push_args(a, &["--tmpfs", "/tmp"]);
    // Create /mnt before applying user mounts that need this directory.
    push_args(a, &["--dir", "/mnt"]);
}

/// Add preset and host capability mounts before private state mounts.
/// In host network mode, mount the resolver after ordinary read-only mounts.
pub(super) fn push_ro_binds(a: &mut Vec<String>, bind: &BindContext<'_>) {
    for path in bind.ro {
        push_args(a, &["--ro-bind", path, path]);
    }
    // Mount the host resolver after ordinary read-only mounts.
    // Later preset mounts can still replace it.
    if bind.network == NetworkMode::Host
        && let Some((src, target)) = bind.resolv
    {
        push_args(a, &["--ro-bind", src, target]);
    }

    for path in bind.rw {
        push_args(a, &["--bind", path, path]);
    }
    // Mount devices after /dev so they remain accessible.
    for path in bind.dev {
        push_args(a, &["--dev-bind", path, path]);
    }
    push_shadowed_ro(a, bind, |_| true);
}

/// Binds are emitted by kind, so a writable ancestor from one preset would hide a
/// read-only descendant from another (`ro = ["~/.nuget/plugins"]` under `rw = ["~/.nuget"]`).
/// Reapply those read-only paths so the narrower definition wins.
///
/// The source of a reapplied path lies inside a tree that agents can write, and bwrap
/// follows links when it mounts. An agent could plant `plugins -> ../.ssh` there, and
/// the next launch would mount the host target over the guest path the link resolves
/// to. So a path is reapplied only while no component below its outermost writable
/// ancestor is a link; otherwise it stays covered by the writable bind, as before.
fn push_shadowed_ro(a: &mut Vec<String>, bind: &BindContext<'_>, keep: impl Fn(&str) -> bool) {
    for path in bind.ro.iter().filter(|path| keep(path)) {
        let outermost = bind
            .rw
            .iter()
            .chain(bind.dev)
            .map(Path::new)
            .filter(|writable| {
                Path::new(path) != *writable && Path::new(path).starts_with(writable)
            })
            .min_by_key(|writable| writable.components().count());
        let Some(writable) = outermost else {
            continue;
        };
        if !plain_below(writable, Path::new(path)) {
            tracing::warn!(
                "not reapplying read-only {path}: a link or missing directory lies below writable {}",
                writable.display()
            );
            continue;
        }
        push_args(a, &["--ro-bind", path, path]);
    }
}

/// Whether every component of `path` below `ancestor` exists and is not a link.
fn plain_below(ancestor: &Path, path: &Path) -> bool {
    let Ok(rest) = path.strip_prefix(ancestor) else {
        return false;
    };
    let mut probe = ancestor.to_path_buf();
    for component in rest.components() {
        let std::path::Component::Normal(name) = component else {
            return false;
        };
        probe.push(name);
        match std::fs::symlink_metadata(&probe) {
            Ok(meta) if !meta.file_type().is_symlink() => {}
            _ => return false,
        }
    }
    true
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
        // The persistent parent hides earlier preset sockets, project mounts (a
        // temporary project lives under /tmp) and other /tmp data. Reapply those
        // descendants, before private overlays.
        let under_tmp = |path: &str| {
            Path::new(path) != Path::new("/tmp") && Path::new(path).starts_with("/tmp")
        };
        // Project mounts first: preset paths inside a project (sockets, private
        // overlays) were already more specific than the project directory.
        for mount in mounts.iter().filter(|m| under_tmp(&m.guest_dir)) {
            push_mount(a, mount);
        }
        for (flag, paths) in [
            ("--ro-bind", bind.ro),
            ("--bind", bind.rw),
            ("--dev-bind", bind.dev),
        ] {
            for path in paths {
                if under_tmp(path) {
                    push_args(a, &[flag, path, path]);
                }
            }
        }
        push_shadowed_ro(a, bind, under_tmp);
    }
    Ok(())
}

/// Mount private state, shared credentials, and DNS files after ordinary paths.
pub(super) fn push_private_binds(
    a: &mut Vec<String>,
    bind: &BindContext<'_>,
) -> anyhow::Result<()> {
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
        && let Some((src, target)) = bind.resolv
    {
        push_args(a, &["--ro-bind", src, target]);
    }
    Ok(())
}

/// Mount the primary project at its configured path.
/// Apply the resolved project mounts.
pub(super) fn push_mounts(a: &mut Vec<String>, mounts: &[ResolvedMount]) {
    for m in mounts {
        push_mount(a, m);
    }
}

fn push_mount(a: &mut Vec<String>, m: &ResolvedMount) {
    match m.mode {
        MountMode::Ro => push_args(a, &["--ro-bind", &m.host_dir, &m.guest_dir]),
        MountMode::Rw | MountMode::Cache => push_args(a, &["--bind", &m.host_dir, &m.guest_dir]),
    }
}

/// Push the fixed environment into `a` and return the descriptor's bwrap options.
pub(super) fn push_env(a: &mut Vec<String>, args: EnvArgs<'_>) -> Vec<String> {
    let EnvArgs {
        cfg,
        home,
        s,
        p,
        mounts,
        presets,
        agent_shell,
        agent_argv,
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

    // Every value from here on can be secret: host and preset passthroughs (GH_TOKEN,
    // ANTHROPIC_API_KEY, PGPASSWORD...), preset literals and the agent token. bwrap reads
    // them from the launch secrets descriptor at this position, so the order below is
    // still the precedence order; argv carries only the fixed values above.
    push_args(a, &["--args", crate::sandbox::SECRET_ARGS_FD]);
    let mut d = Vec::new();

    // Keep the standard host variables needed by existing configurations after --clearenv.
    // Agents need PATH to find executables.
    let mut passed: Vec<String> = vec!["LESSUTFCHARDEF".into()];
    for (k, v) in environment.text_vars() {
        if BASE_ENV.contains(&k) || k.starts_with("LC_") {
            push_args(&mut d, &["--setenv", k, v]);
            passed.push(k.to_owned());
        }
    }

    let mut env: Vec<&str> = Vec::new();
    for pr in presets {
        env.extend(pr.env.iter().map(String::as_str));
    }

    for k in env {
        if passed.iter().any(|seen| seen == k) {
            continue;
        }
        passed.push(k.to_string());
        if let Some(v) = environment.get(k) {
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

    // slopd captures Pi and Codex prompts before they enter tmux.
    // Disable the project's Pi title extension in managed sessions.
    // This prevents duplicate title updates and removes the extension's project-trust and OpenRouter-key requirements.
    if agent_argv.first().is_some_and(|command| {
        Path::new(command)
            .file_name()
            .is_some_and(|name| name == "pi")
    }) {
        push_args(&mut d, &["--setenv", "SLOPWORLD_PI_TITLES", "never"]);
    }

    if let Some(token) = s.daemon_token.as_deref() {
        // Set the agent token after preset values so a preset cannot replace it with the root token.
        // This also removes the need to mount endpoints/local.toml, which contains the root token.
        let url = crate::endpoint::url_for(&cfg.daemon.bind);
        push_args(&mut d, &["--setenv", "SLOPD_URL", &url]);
        push_args(&mut d, &["--setenv", "SLOPD_TOKEN", token]);
    }
    d
}

/// The host's `/etc/resolv.conf` often points to a file in `/run`, which the sandbox does not mount.
/// Use the systemd-resolved stub when available so split-DNS routing works.
pub(super) fn resolver_bind(
    network: NetworkMode,
    dns: &DnsConfig,
    state_id: &str,
) -> Option<(String, String)> {
    resolver_bind_to(network, dns, state_id, resolver_target())
}

pub(super) fn resolver_bind_to(
    network: NetworkMode,
    dns: &DnsConfig,
    state_id: &str,
    target: Option<String>,
) -> Option<(String, String)> {
    let target = target.unwrap_or_else(|| "/etc/resolv.conf".into());
    if network == NetworkMode::Host {
        Some(match dns {
            DnsConfig::Resolved => {
                let stub = "/run/systemd/resolve/stub-resolv.conf";
                let src = if Path::new(stub).exists() {
                    stub.to_string()
                } else {
                    target.clone()
                };
                (src, target)
            }
            DnsConfig::Servers { .. } => (
                private_resolver_path(state_id)
                    .ok()?
                    .to_string_lossy()
                    .into_owned(),
                target,
            ),
        })
    } else if network == NetworkMode::Private {
        Some((
            private_resolver_path(state_id)
                .ok()?
                .to_string_lossy()
                .into_owned(),
            target,
        ))
    } else {
        None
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
