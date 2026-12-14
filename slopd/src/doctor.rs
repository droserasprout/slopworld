//! Read-only host readiness checks behind `GET /api/doctor`: whether this daemon, from its
//! own environment, can start sandboxes and agents and is reached safely.
//!
//! Gathering reads sysctls and files and runs short, time-boxed probes; each `*_check`
//! function then judges plain facts, so the verdicts and fix texts are testable without the
//! host. Nothing here changes the host. `slopctl doctor` renders the report and adds its own
//! client-side checks; sandbox launch construction stays with `sandbox`, profiles with
//! `profiles`, and browser origin policy with `api::browser_auth`.

use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use serde::Serialize;

use crate::agent_templates::AgentTemplate;
use crate::config::Config;
use crate::presets::Table;

/// Oldest tmux the daemon supports; the Linux install guide names the same floor.
const TMUX_FLOOR: (u32, u32) = (3, 7);
/// Each probe is time-boxed: a hung helper must not hold the report.
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
/// Probe output shown to the user is one short line.
const OUTPUT_LIMIT: usize = 200;
const DOCS: &str = "https://slopworld.space/docs";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Level {
    Ok,
    Warn,
    Fail,
}

/// One line of the report. `fix` is empty for `ok` and names a command or a docs page otherwise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Check {
    pub(crate) id: String,
    pub(crate) level: Level,
    pub(crate) summary: String,
    pub(crate) fix: String,
}

impl Check {
    fn ok(id: impl Into<String>, summary: impl Into<String>) -> Self {
        Self::new(id, Level::Ok, summary, "")
    }

    fn new(
        id: impl Into<String>,
        level: Level,
        summary: impl Into<String>,
        fix: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            level,
            summary: summary.into(),
            fix: fix.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Report {
    pub(crate) checks: Vec<Check>,
}

/// What a helper program answered. `Missing` means it is not on the daemon's PATH.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Probe {
    Missing,
    Ran { success: bool, line: String },
    Error(String),
}

impl Probe {
    fn succeeded(&self) -> bool {
        matches!(self, Self::Ran { success: true, .. })
    }
}

/// Kernel switches that decide whether an unprivileged user may create a user namespace.
/// `None` means the switch does not exist on this kernel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct UsernsSysctls {
    pub(crate) max_user_namespaces: Option<u64>,
    /// Debian's `kernel.unprivileged_userns_clone`.
    pub(crate) unprivileged_clone: Option<u64>,
    /// Ubuntu's `kernel.apparmor_restrict_unprivileged_userns`.
    pub(crate) apparmor_restrict: Option<u64>,
}

/// Run every check from the daemon's own environment. `templates` is the accepted catalog.
/// Probes run concurrently; file reads and PATH scans run on a blocking thread.
pub(crate) async fn run(
    cfg: std::sync::Arc<Config>,
    templates: Vec<AgentTemplate>,
    table: std::sync::Arc<Table>,
) -> Report {
    let sidecar = crate::runtime::is_sidecar();
    let (bwrap, pasta, tmux, systemd_state) = tokio::join!(
        probe("bwrap", &BWRAP_PROBE),
        probe("pasta", &["--version"]),
        probe("tmux", &["-V"]),
        systemd_state(sidecar),
    );
    let host = tokio::task::spawn_blocking(move || {
        let probes = Probes {
            bwrap,
            pasta,
            tmux,
            systemd_state,
        };
        host_checks(sidecar, &cfg, &templates, &table, &probes)
    })
    .await
    .unwrap_or_else(|error| {
        vec![Check::new(
            "doctor",
            Level::Fail,
            format!("the host checks stopped: {error}"),
            "slopctl logs shows the daemon's error",
        )]
    });
    Report { checks: host }
}

/// What the helper programs answered, gathered concurrently before the host reads.
struct Probes {
    bwrap: Probe,
    pasta: Probe,
    tmux: Probe,
    systemd_state: Probe,
}

fn host_checks(
    sidecar: bool,
    cfg: &Config,
    templates: &[AgentTemplate],
    table: &Table,
    probes: &Probes,
) -> Vec<Check> {
    let sysctls = read_userns_sysctls();
    let raw_url = std::env::var("SLOPD_WEB_URL").ok();
    let mut checks = vec![
        bwrap_check(&probes.bwrap, &sysctls),
        userns_check(&sysctls, probes.bwrap.succeeded()),
        pasta_check(&probes.pasta),
        tun_check(tun_access()),
        tmux_check(&probes.tmux),
        systemd_check(
            sidecar,
            crate::runtime::find_executable("systemd-run").is_some(),
            &probes.systemd_state,
        ),
        linger_check(sidecar, lingering()),
        bind_check(sidecar, &cfg.daemon.bind),
        web_url_check(
            raw_url.as_deref(),
            crate::api::browser_auth::public_url().map(String::from),
            bind_is_loopback(&cfg.daemon.bind) || sidecar,
        ),
    ];
    checks.extend(agent_checks(cfg, templates, table));
    checks
}

// --- Probes and host reads -------------------------------------------------------------------

/// The namespaces of a real launch (`sandbox::bind` skeleton) around `true`, with nothing
/// writable: proves bwrap can create them from the daemon's context.
const BWRAP_PROBE: [&str; 11] = [
    "--die-with-parent",
    "--unshare-all",
    "--ro-bind",
    "/",
    "/",
    "--proc",
    "/proc",
    "--dev",
    "/dev",
    "--",
    "true",
];

/// Run `program` from the daemon PATH with `args`, and keep the first line it printed.
async fn probe(program: &str, args: &[&str]) -> Probe {
    let Some(path) = crate::runtime::find_executable(program) else {
        return Probe::Missing;
    };
    let mut command = tokio::process::Command::new(path);
    command.args(args);
    match crate::process::run_bounded(
        &mut command,
        PROBE_TIMEOUT,
        crate::process::CaptureLimits {
            stdout: 4096,
            stderr: 4096,
        },
    )
    .await
    {
        Ok(output) => Probe::Ran {
            success: output.status.success(),
            line: first_line(&output.stdout)
                .or_else(|| first_line(&output.stderr))
                .unwrap_or_default(),
        },
        Err(error) => Probe::Error(format!("{error:#}")),
    }
}

fn first_line(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    Some(line.chars().take(OUTPUT_LIMIT).collect())
}

fn read_userns_sysctls() -> UsernsSysctls {
    let read = |path: &str| {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| text.trim().parse().ok())
    };
    UsernsSysctls {
        max_user_namespaces: read("/proc/sys/user/max_user_namespaces"),
        unprivileged_clone: read("/proc/sys/kernel/unprivileged_userns_clone"),
        apparmor_restrict: read("/proc/sys/kernel/apparmor_restrict_unprivileged_userns"),
    }
}

/// Open the TUN device the way pasta does, without configuring an interface.
fn tun_access() -> Result<(), std::io::ErrorKind> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/net/tun")
        .map(drop)
        .map_err(|error| error.kind())
}

/// The user manager's state, as `systemctl --user is-system-running` reports it.
async fn systemd_state(sidecar: bool) -> Probe {
    if sidecar {
        return Probe::Missing;
    }
    probe("systemctl", &["--user", "is-system-running"]).await
}

/// systemd keeps one flag file per lingering user; `None` when the user has no name.
fn lingering() -> Option<bool> {
    let user = nix::unistd::User::from_uid(nix::unistd::getuid()).ok()??;
    Some(
        Path::new("/var/lib/systemd/linger")
            .join(user.name)
            .exists(),
    )
}

// --- Verdicts --------------------------------------------------------------------------------

pub(crate) fn bwrap_check(probe: &Probe, sysctls: &UsernsSysctls) -> Check {
    const ID: &str = "sandbox.bwrap";
    match probe {
        Probe::Missing => Check::new(
            ID,
            Level::Fail,
            "bwrap is not on the daemon PATH; no sandboxed agent can start",
            "Install Bubblewrap (package bubblewrap), then restart slopd",
        ),
        Probe::Ran { success: true, .. } => Check::ok(ID, "bwrap starts a sandbox"),
        Probe::Ran { line, .. } | Probe::Error(line) => Check::new(
            ID,
            Level::Fail,
            format!("bwrap cannot start a sandbox: {}", or_unknown(line)),
            userns_fix(sysctls).unwrap_or_else(|| {
                format!("See {DOCS}/sandbox/sandboxing.html and the daemon log (slopctl logs)")
            }),
        ),
    }
}

/// The sysctl that blocks user namespaces, judged on its own; `bwrap_works` settles the
/// AppArmor case, where bwrap may hold a profile that exempts it.
pub(crate) fn userns_check(sysctls: &UsernsSysctls, bwrap_works: bool) -> Check {
    const ID: &str = "sandbox.userns";
    if sysctls.max_user_namespaces == Some(0) || sysctls.unprivileged_clone == Some(0) {
        return Check::new(
            ID,
            Level::Fail,
            "unprivileged user namespaces are disabled",
            userns_fix(sysctls).unwrap_or_default(),
        );
    }
    if sysctls.apparmor_restrict == Some(1) {
        if bwrap_works {
            return Check::ok(
                ID,
                "AppArmor restricts unprivileged user namespaces, and bwrap is allowed",
            );
        }
        return Check::new(
            ID,
            Level::Fail,
            "AppArmor restricts unprivileged user namespaces (kernel.apparmor_restrict_unprivileged_userns=1)",
            userns_fix(sysctls).unwrap_or_default(),
        );
    }
    Check::ok(ID, "unprivileged user namespaces are allowed")
}

fn userns_fix(sysctls: &UsernsSysctls) -> Option<String> {
    let persist = "and persist it in /etc/sysctl.d/";
    if sysctls.max_user_namespaces == Some(0) {
        return Some(format!(
            "sudo sysctl -w user.max_user_namespaces=15000, {persist}"
        ));
    }
    if sysctls.unprivileged_clone == Some(0) {
        return Some(format!(
            "sudo sysctl -w kernel.unprivileged_userns_clone=1, {persist}"
        ));
    }
    if sysctls.apparmor_restrict == Some(1) {
        return Some(format!(
            "Give bwrap an AppArmor profile that allows userns, or run sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0, {persist}"
        ));
    }
    None
}

pub(crate) fn pasta_check(probe: &Probe) -> Check {
    const ID: &str = "sandbox.pasta";
    match probe {
        Probe::Missing => Check::new(
            ID,
            Level::Fail,
            "pasta is not on the daemon PATH; agents on the private network cannot start",
            "Install passt (it provides pasta), then restart slopd",
        ),
        Probe::Ran {
            success: true,
            line,
        } => Check::ok(ID, or_unknown(line)),
        Probe::Ran { line, .. } | Probe::Error(line) => Check::new(
            ID,
            Level::Fail,
            format!("pasta does not run: {}", or_unknown(line)),
            "Reinstall passt, then restart slopd",
        ),
    }
}

pub(crate) fn tun_check(access: Result<(), std::io::ErrorKind>) -> Check {
    const ID: &str = "sandbox.tun";
    match access {
        Ok(()) => Check::ok(ID, "/dev/net/tun is usable"),
        Err(std::io::ErrorKind::NotFound) => Check::new(
            ID,
            Level::Fail,
            "/dev/net/tun is missing; agents on the private network cannot start",
            "sudo modprobe tun (in a container, pass --device /dev/net/tun)",
        ),
        Err(kind) => Check::new(
            ID,
            Level::Fail,
            format!("/dev/net/tun cannot be opened: {kind}"),
            "Make /dev/net/tun readable and writable by the daemon's user (mode 0666 is the default)",
        ),
    }
}

pub(crate) fn tmux_check(probe: &Probe) -> Check {
    const ID: &str = "tmux";
    let floor = format!("{}.{}", TMUX_FLOOR.0, TMUX_FLOOR.1);
    match probe {
        Probe::Missing => Check::new(
            ID,
            Level::Fail,
            "tmux is not on the daemon PATH",
            format!("Install tmux {floor} or newer, then restart slopd"),
        ),
        Probe::Ran {
            success: true,
            line,
        } => match tmux_version(line) {
            Some(version) if version >= TMUX_FLOOR => Check::ok(ID, line.clone()),
            Some(_) => Check::new(
                ID,
                Level::Fail,
                format!("{line} is older than {floor}"),
                format!("Install tmux {floor} or newer, then restart slopd"),
            ),
            None => Check::new(
                ID,
                Level::Warn,
                format!("unrecognized tmux version: {}", or_unknown(line)),
                format!("SlopWorld needs tmux {floor} or newer"),
            ),
        },
        Probe::Ran { line, .. } | Probe::Error(line) => Check::new(
            ID,
            Level::Fail,
            format!("tmux -V failed: {}", or_unknown(line)),
            format!("Reinstall tmux {floor} or newer, then restart slopd"),
        ),
    }
}

/// `tmux 3.7`, `tmux 3.6a` and `tmux next-3.8` give (major, minor); `tmux master` gives none.
pub(crate) fn tmux_version(line: &str) -> Option<(u32, u32)> {
    let version = line.split_whitespace().nth(1)?;
    let version = version.strip_prefix("next-").unwrap_or(version);
    let (major, rest) = version.split_once('.')?;
    let minor: String = rest.chars().take_while(char::is_ascii_digit).collect();
    Some((major.parse().ok()?, minor.parse().ok()?))
}

/// Resource limits run each launch in a `systemd-run --user` scope; agents without limits
/// do not need it, so this never fails.
pub(crate) fn systemd_check(sidecar: bool, systemd_run: bool, state: &Probe) -> Check {
    const ID: &str = "systemd";
    if sidecar {
        return Check::ok(
            ID,
            "not used in the sidecar; the container is the resource budget",
        );
    }
    let fix_unreachable =
        "Run slopd as a systemd user service (systemctl --user enable --now slopd.service)";
    if !systemd_run {
        return Check::new(
            ID,
            Level::Warn,
            "systemd-run is not on the daemon PATH; agents with resource limits cannot start",
            "Install systemd, or remove resource limits from agents",
        );
    }
    match state {
        Probe::Ran { line, .. } if line == "running" => {
            Check::ok(ID, "systemd-run and the user manager are available")
        }
        Probe::Ran { line, .. } if line == "degraded" => Check::new(
            ID,
            Level::Warn,
            "the systemd user manager is degraded: a user unit failed",
            "systemctl --user --failed shows the failed units",
        ),
        Probe::Ran { line, .. } | Probe::Error(line) => Check::new(
            ID,
            Level::Warn,
            format!(
                "the systemd user manager is not reachable ({}); agents with resource limits cannot start",
                or_unknown(line)
            ),
            fix_unreachable,
        ),
        Probe::Missing => Check::new(
            ID,
            Level::Warn,
            "systemctl is not on the daemon PATH; agents with resource limits may not start",
            fix_unreachable,
        ),
    }
}

pub(crate) fn linger_check(sidecar: bool, lingering: Option<bool>) -> Check {
    const ID: &str = "linger";
    match (sidecar, lingering) {
        (true, _) => Check::ok(
            ID,
            "not used in the sidecar; the container runtime keeps it running",
        ),
        (false, Some(true)) => Check::ok(ID, "lingering is on; agents outlive your logins"),
        (false, Some(false)) => Check::new(
            ID,
            Level::Warn,
            "lingering is off: slopd and its agents stop when your last login session ends",
            "sudo loginctl enable-linger \"$USER\"",
        ),
        (false, None) => Check::new(
            ID,
            Level::Warn,
            "cannot tell whether lingering is on: the daemon's user has no name",
            "loginctl show-user \"$USER\" --property=Linger",
        ),
    }
}

fn bind_is_loopback(bind: &str) -> bool {
    bind.parse::<SocketAddr>()
        .is_ok_and(|addr| addr.ip().is_loopback())
}

/// The daemon serves plain HTTP; off loopback, the root token crosses the network in clear.
/// The sidecar binds the wildcard inside its container, and Docker publishes it on loopback.
pub(crate) fn bind_check(sidecar: bool, bind: &str) -> Check {
    const ID: &str = "transport.bind";
    if sidecar {
        return Check::ok(
            ID,
            format!("{bind} in the container, published on host loopback"),
        );
    }
    match bind.parse::<SocketAddr>() {
        Ok(addr) if addr.ip().is_loopback() => Check::ok(ID, format!("listening on {addr}")),
        Ok(addr) => Check::new(
            ID,
            Level::Warn,
            format!("listening on {addr} over plain HTTP: tokens cross the network unencrypted"),
            format!(
                "Bind 127.0.0.1 and reach the daemon through an SSH tunnel or an HTTPS proxy: {DOCS}/installation/linux.html#remote-connection"
            ),
        ),
        Err(_) => Check::new(
            ID,
            Level::Warn,
            format!("daemon.bind {bind:?} is not an address and port"),
            "slopctl config get daemon.bind",
        ),
    }
}

/// `raw` is the variable as set; `accepted` is what browser pairing uses, `None` when
/// rejected. A rejected value is never echoed: it may carry credentials.
pub(crate) fn web_url_check(raw: Option<&str>, accepted: Option<String>, loopback: bool) -> Check {
    const ID: &str = "transport.web_url";
    let docs = format!("{DOCS}/installation/linux.html#browser-access");
    match (
        raw.map(str::trim).filter(|value| !value.is_empty()),
        accepted,
    ) {
        (Some(_), Some(url)) => Check::ok(ID, format!("browsers pair at {url}")),
        (Some(_), None) => Check::new(
            ID,
            Level::Fail,
            "SLOPD_WEB_URL is set but ignored: it must be an https URL (http only on loopback) without credentials, query or fragment",
            format!(
                "Correct SLOPD_WEB_URL in the daemon's environment, then restart slopd: {docs}"
            ),
        ),
        (None, _) if loopback => {
            Check::ok(ID, "SLOPD_WEB_URL unset; browsers pair through loopback")
        }
        (None, _) => Check::new(
            ID,
            Level::Warn,
            "SLOPD_WEB_URL unset: browsers at the daemon's network address cannot pair",
            format!(
                "Pair through an SSH tunnel, or set SLOPD_WEB_URL to an HTTPS proxy address: {docs}"
            ),
        ),
    }
}

/// For each template, whether its agent's executable resolves and whether each app profile
/// it mounts holds a login. Credentials are only tested for presence.
fn agent_checks(cfg: &Config, templates: &[AgentTemplate], table: &Table) -> Vec<Check> {
    if templates.is_empty() {
        return vec![Check::ok("agents", "no agent templates to check")];
    }
    let mut checks = Vec::new();
    for template in templates {
        let session = template.instantiate(template.name.clone(), String::new());
        let command = cfg.command_of(&session);
        checks.push(executable_check(
            &template.name,
            &command,
            resolve_executable(&command),
        ));
        for app in crate::profiles::apps_of(cfg, &session, table) {
            let Some(app) = crate::profiles::app(app) else {
                continue;
            };
            let profile = crate::profiles::name_of(&session);
            let state = match crate::profiles::dir(app.name, profile) {
                Ok(dir) if dir.join(app.credentials).is_file() => ProfileState::LoggedIn,
                Ok(dir) if dir.is_dir() => ProfileState::NoLogin,
                Ok(_) | Err(_) => ProfileState::Missing,
            };
            checks.push(profile_check(&template.name, app, profile, state));
        }
    }
    checks
}

/// The command line's program, resolved as a launch resolves it: absolute paths as they
/// are, bare names through the daemon PATH that sandboxes inherit. `Err` carries the name.
fn resolve_executable(command: &str) -> Result<String, String> {
    let program = crate::sandbox::shell_split(command)
        .ok()
        .and_then(|words| words.into_iter().find(|word| !word.is_empty()))
        .ok_or_else(String::new)?;
    let path = Path::new(&program);
    if path.is_absolute() {
        return crate::runtime::is_executable(path)
            .then(|| program.clone())
            .ok_or(program);
    }
    crate::runtime::find_executable(&program).ok_or(program)
}

pub(crate) fn executable_check(
    template: &str,
    command: &str,
    resolved: Result<String, String>,
) -> Check {
    let id = format!("agent.{template}");
    match resolved {
        Ok(path) => Check::ok(id, format!("{template} runs {path}")),
        Err(program) if command.trim().is_empty() || program.is_empty() => Check::new(
            id,
            Level::Fail,
            format!("{template} has no command: its command preset is missing"),
            format!(
                "Choose an installed command in the template editor: {DOCS}/agents/configuring-agents.html"
            ),
        ),
        Err(program) => Check::new(
            id,
            Level::Fail,
            format!("{template} runs {program}, which is not on the daemon PATH"),
            format!(
                "Install {program} system-wide, or add its directory to the user manager's PATH and restart slopd: {DOCS}/installation/linux.html#start-the-daemon"
            ),
        ),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProfileState {
    LoggedIn,
    NoLogin,
    Missing,
}

pub(crate) fn profile_check(
    template: &str,
    app: &crate::profiles::App,
    profile: &str,
    state: ProfileState,
) -> Check {
    let id = format!("profile.{template}.{}", app.name);
    let app = app.label;
    let manage = "Settings > Storage > App profiles";
    match state {
        ProfileState::LoggedIn => Check::ok(id, format!("{app} profile {profile} has a login")),
        ProfileState::NoLogin => Check::new(
            id,
            Level::Warn,
            format!("{app} profile {profile} has no login; {template} agents will ask for one"),
            format!(
                "Start an agent from {template} and log in; the login stays in profile {profile}"
            ),
        ),
        ProfileState::Missing => Check::new(
            id,
            Level::Warn,
            format!("{app} profile {profile} does not exist yet"),
            format!("Create it under {manage}, then log in from an agent on it"),
        ),
    }
}

fn or_unknown(line: &str) -> &str {
    if line.is_empty() { "no output" } else { line }
}

#[cfg(test)]
#[path = "doctor_tests.rs"]
mod tests;
