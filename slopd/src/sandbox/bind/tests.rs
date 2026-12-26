use super::*;
use crate::config::Limits;
use crate::desktop::Environment;
use crate::presets::Table;
use crate::sandbox::{
    PANE_TERM, build_argv, build_argv_in, persistent_tmp_path, presets_for, private_path,
    private_resolver_path, validate_preset,
};

fn launch_plan_fixture() -> LaunchPlan {
    let cfg = Config::default();
    let s = SessionCfg {
        name: "a".into(),
        project: "p".into(),
        sandbox: vec!["x11".into()],
        ..Default::default()
    };
    let p = ProjectCfg::at("p", "/tmp");
    crate::sandbox::build_plan(
        &cfg,
        &s,
        &p,
        &crate::sandbox::presets_for(&cfg, &s, &p, &crate::presets::table()).unwrap(),
        &crate::worktrees::Store::default(),
        &Environment::inherited(),
    )
    .expect("sandbox plan")
}

fn argv() -> Vec<String> {
    launch_plan_fixture().lower_resolved()
}

fn at(a: &[String], needle: &str) -> usize {
    a.iter()
        .position(|x| x == needle)
        .unwrap_or_else(|| panic!("no {needle} in {a:?}"))
}

#[test]
fn later_presets_win_at_the_same_resolved_path_across_access_modes() {
    let root = tempfile::tempdir().unwrap();
    let checkout = root.path().join("checkout");
    let target = root.path().join("shared");
    let alias = root.path().join("alias");
    std::fs::create_dir(&checkout).unwrap();
    std::fs::create_dir(&target).unwrap();
    std::os::unix::fs::symlink(&target, &alias).unwrap();
    let checkout = ProjectCfg::at("repo", checkout.to_str().unwrap());
    let session = SessionCfg::named("agent").in_project("repo");
    let expose = SandboxPreset {
        rw: vec![target.to_str().unwrap().into()],
        ..Default::default()
    };
    let hide = SandboxPreset {
        hide: vec![alias.to_str().unwrap().into()],
        ..Default::default()
    };
    let target = target.canonicalize().unwrap();
    let target = target.to_str().unwrap();
    for (presets, expected) in [
        ([&expose, &hide], ["--tmpfs", target].as_slice()),
        ([&hide, &expose], ["--bind", target, target].as_slice()),
    ] {
        let plan = crate::sandbox::build_plan(
            &Config::default(),
            &session,
            &checkout,
            &presets,
            &crate::worktrees::Store::default(),
            &Environment::inherited(),
        )
        .unwrap();
        let end = plan.mounts.iter().rposition(|arg| arg == target).unwrap() + 1;
        assert_eq!(&plan.mounts[end - expected.len()..end], expected);
    }
}

#[test]
fn arbitrary_mounts_keep_paths_modes_and_missing_sources_fail_launch() {
    use crate::config::{Mount, MountMode};
    let root = crate::test_support::fixture("path-mount");
    let file = root.join("input.txt");
    std::fs::write(&file, "input").unwrap();
    let mut project = ProjectCfg {
        name: "repo".into(),
        dir: root.to_string_lossy().into(),
        mounts: vec![Mount {
            from: file.to_string_lossy().into(),
            to: "/mnt/custom.txt".into(),
            mode: MountMode::Ro,
        }],
        ..Default::default()
    };
    let session = SessionCfg::named("agent").in_project("repo");
    let argv = build_argv(&Config::default(), &session, &project).unwrap();
    assert!(argv.windows(3).any(|w| w[0] == "--ro-bind"
        && w[1] == file.to_string_lossy()
        && w[2] == "/mnt/custom.txt"));
    project.mounts[0].from = root.join("missing").to_string_lossy().into();
    assert!(
        build_argv(&Config::default(), &session, &project)
            .unwrap_err()
            .to_string()
            .contains("does not exist")
    );
}

#[test]
fn path_mounts_cannot_recover_private_sources_and_private_overlays_win() {
    use crate::config::{Mount, MountMode};
    let root = std::env::temp_dir().join(format!("slopd-private-mount-{}", uuid::Uuid::new_v4()));
    let private = root.join("private");
    let public = root.join("public");
    std::fs::create_dir_all(&private).unwrap();
    std::fs::create_dir_all(&public).unwrap();
    let session = SessionCfg {
        name: "agent".into(),
        project: "repo".into(),
        cmd: Some("true".into()),
        sandbox: vec!["saved".into()],
        ..Default::default()
    };
    let table = crate::test_support::table_with([crate::presets::SandboxPreset {
        name: "saved".into(),
        private: vec![private.to_string_lossy().into()],
        ..Default::default()
    }]);
    let mut project = ProjectCfg {
        name: "repo".into(),
        dir: public.to_string_lossy().into(),
        mounts: vec![Mount {
            from: private.to_string_lossy().into(),
            to: "/mnt/leak".into(),
            mode: MountMode::Rw,
        }],
        ..Default::default()
    };
    assert!(
        build_argv_in(&Config::default(), &session, &project, &table)
            .unwrap_err()
            .to_string()
            .contains("private preset state")
    );
    project.mounts[0].from = public.to_string_lossy().into();
    project.mounts[0].to = private.to_string_lossy().into();
    let argv = build_argv_in(&Config::default(), &session, &project, &table).unwrap();
    let targets: Vec<_> = argv
        .windows(3)
        .filter(|w| w[0] == "--bind" && w[2] == private.to_string_lossy())
        .collect();
    assert_eq!(targets.len(), 2);
    assert_eq!(targets[0][1], public.to_string_lossy());
    assert_ne!(targets[1][1], public.to_string_lossy());
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn primary_aliases_cannot_expose_private_originals() {
    use std::os::unix::fs::symlink;

    let root = std::env::temp_dir().join(format!("slopd-primary-alias-{}", uuid::Uuid::new_v4()));
    let private = root.join("private");
    let alias = root.join("alias");
    std::fs::create_dir_all(private.join("child")).unwrap();
    symlink(&private, &alias).unwrap();
    let session = SessionCfg {
        name: "agent".into(),
        project: "repo".into(),
        cmd: Some("true".into()),
        sandbox: vec!["saved".into()],
        ..Default::default()
    };
    let table = crate::test_support::table_with([crate::presets::SandboxPreset {
        name: "saved".into(),
        private: vec![private.to_string_lossy().into()],
        ..Default::default()
    }]);
    let mut project = ProjectCfg::named("repo");
    for source in [&alias, &alias.join("child"), &private.join("child")] {
        project.dir = source.to_string_lossy().into();
        let error = build_argv_in(&Config::default(), &session, &project, &table).unwrap_err();
        assert!(
            error.to_string().contains("private preset state"),
            "{error}"
        );
    }
    // The containing workspace remains usable. Private mounts hide the original files.
    project.dir = root.to_string_lossy().into();
    let argv = build_argv_in(&Config::default(), &session, &project, &table).unwrap();
    assert!(argv.windows(3).any(|w| w[0] == "--bind"
        && w[2] == private.to_string_lossy()
        && w[1] != private.to_string_lossy()));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn network_mode_selects_the_expected_namespace() {
    let cfg = Config::default();
    let mut s = SessionCfg::named("a").in_project("p");

    let p = ProjectCfg::at("p", "/tmp");
    s.network = NetworkMode::None;
    let none = build_argv(&cfg, &s, &p).expect("no-network argv");
    assert_eq!((none[0].as_str(), none[5].as_str()), ("/bin/sh", "bwrap"));
    assert!(!none.contains(&"--share-net".into()));

    s.network = NetworkMode::Host;
    let host = build_argv(&cfg, &s, &p).expect("host-network argv");
    assert_eq!((host[0].as_str(), host[5].as_str()), ("/bin/sh", "bwrap"));
    assert!(host.contains(&"--share-net".into()));

    s.network = NetworkMode::Private;
    let private = build_argv(&cfg, &s, &p).expect("private-network argv");
    assert_eq!(private[0], "pasta");
    assert!(private.contains(&"--ipv4-only".into()));
    assert!(private.contains(&"--tcp-ports".into()));
    assert!(private.contains(&"none".into()));
    assert!(private.contains(&"--share-net".into()));
    assert!(private.contains(&PRIVATE_ADDRESS.into()));
    assert!(
        private
            .windows(2)
            .any(|w| w[0] == "--tcp-ns" && w[1] == "7717")
    );
    assert!(!private.contains(&"--map-host-loopback".into()));
    assert!(
        private
            .windows(2)
            .any(|w| w[0] == "--netmask" && w[1] == PRIVATE_NETMASK)
    );
    let resolved: Vec<_> = private
        .windows(2)
        .filter(|w| w[0] == "--dns-host")
        .map(|w| w[1].as_str())
        .collect();
    assert_eq!(resolved, crate::sandbox::dns_servers(&DnsConfig::Resolved));

    s.dns = DnsConfig::Servers {
        servers: vec!["10.0.0.53".parse().unwrap(), "10.0.0.54".parse().unwrap()],
    };
    let explicit = build_argv(&cfg, &s, &p).expect("explicit DNS argv");
    let hosts: Vec<_> = explicit
        .windows(2)
        .filter(|w| w[0] == "--dns-host")
        .map(|w| w[1].as_str())
        .collect();
    assert_eq!(hosts, vec!["10.0.0.53", "10.0.0.54"]);
}

#[test]
fn sandbox_preserves_daemon_identity_for_account_home_lookup() {
    let cfg = Config::default();
    let project = ProjectCfg::at("p", "/tmp");
    let uid = nix::unistd::getuid().as_raw().to_string();
    let gid = nix::unistd::getgid().as_raw().to_string();
    for network in [NetworkMode::None, NetworkMode::Private, NetworkMode::Host] {
        let session = SessionCfg {
            name: "a".into(),
            project: "p".into(),
            network,
            ..Default::default()
        };
        let plan = crate::sandbox::build_plan(
            &cfg,
            &session,
            &project,
            &crate::sandbox::presets_for(&cfg, &session, &project, &crate::presets::table())
                .unwrap(),
            &crate::worktrees::Store::default(),
            &Environment::inherited(),
        )
        .unwrap();
        assert!(plan.bwrap.iter().any(|arg| arg == "--unshare-all"));
        for (flag, value) in [("--uid", &uid), ("--gid", &gid)] {
            let values: Vec<_> = plan
                .bwrap
                .windows(2)
                .filter(|args| args[0] == flag)
                .map(|args| &args[1])
                .collect();
            assert_eq!(values, vec![value]);
        }
    }
}

#[test]
fn private_network_forwards_only_a_local_daemon_port() {
    let mut cfg = Config::default();
    let s = SessionCfg {
        name: "a".into(),
        project: "p".into(),
        network: NetworkMode::Private,
        ..Default::default()
    };
    let p = ProjectCfg::at("p", "/tmp");
    cfg.daemon.bind = "127.0.0.1:8899".into();
    let local = build_argv(&cfg, &s, &p).unwrap();
    assert!(
        local
            .windows(2)
            .any(|w| w[0] == "--tcp-ns" && w[1] == "8899")
    );

    cfg.daemon.bind = "10.0.0.5:8899".into();
    let remote = build_argv(&cfg, &s, &p).unwrap();
    assert!(
        remote
            .windows(2)
            .any(|w| w[0] == "--tcp-ns" && w[1] == "none")
    );

    cfg.daemon.bind = "127.0.0.2:8899".into();
    let other_loopback = build_argv(&cfg, &s, &p).unwrap();
    assert!(
        other_loopback
            .windows(2)
            .any(|w| w[0] == "--tcp-ns" && w[1] == "none")
    );
}

#[test]
fn an_agent_can_widen_the_project_network_default() {
    let cfg = Config::default();
    let s = SessionCfg {
        name: "a".into(),
        project: "p".into(),
        network: NetworkMode::Host,
        ..Default::default()
    };
    let p = ProjectCfg::at("p", "/tmp");

    let argv = build_argv(&cfg, &s, &p).expect("widened host-network argv");
    assert_eq!((argv[0].as_str(), argv[5].as_str()), ("/bin/sh", "bwrap"));
    assert!(argv.contains(&"--share-net".into()));
}

#[test]
fn resource_limits_wrap_the_agent_in_a_systemd_scope() {
    let cfg = Config::default();
    let s = SessionCfg {
        name: "a".into(),
        project: "p".into(),
        network: NetworkMode::None,
        limits: Limits {
            memory_mb: Some(512),
            pids: Some(64),
            nofile: None,
            cpu_pct: Some(150),
        },
        ..Default::default()
    };
    let p = ProjectCfg::at("p", "/tmp");
    let a = build_argv(&cfg, &s, &p).expect("scoped argv");

    // Outermost: the scope is the very first thing, ahead of bwrap.
    assert_eq!(a[0], "systemd-run");
    assert!(a.contains(&"--scope".into()));
    assert!(
        a.windows(2)
            .any(|w| w[0] == "--property" && w[1] == "MemoryMax=512M")
    );
    assert!(
        a.windows(2)
            .any(|w| w[0] == "--property" && w[1] == "TasksMax=64")
    );
    assert!(
        a.windows(2)
            .any(|w| w[0] == "--property" && w[1] == "CPUQuota=150%")
    );
    // An OOM kill inside the limit takes the offender, not the whole agent scope.
    assert!(
        a.windows(2)
            .any(|w| w[0] == "--property" && w[1] == "OOMPolicy=continue")
    );
    // An unset cap is absent, never zero.
    assert!(!a.iter().any(|x| x.starts_with("LimitNOFILE")));
    // bwrap follows the scope's own `--` separator.
    let sep = a.iter().position(|x| x == "--").expect("scope separator");
    assert_eq!(
        (a[sep + 1].as_str(), a[sep + 6].as_str()),
        ("/bin/sh", "bwrap")
    );
}

#[test]
fn no_limits_leaves_the_argv_unwrapped() {
    let cfg = Config::default();
    let s = SessionCfg::named("a").in_project("p");
    let p = ProjectCfg::at("p", "/tmp");
    let a = build_argv(&cfg, &s, &p).expect("argv");
    assert!(!a.contains(&"systemd-run".into()));
}

#[test]
fn private_resolver_binds_to_the_canonical_target() {
    let Some(target) = resolver_target() else {
        return;
    };
    let cfg = Config::default();
    let s = SessionCfg::named("resolver-test").in_project("p");
    let p = ProjectCfg::at("p", "/tmp");
    let a = build_argv(&cfg, &s, &p).expect("private sandbox argv");
    let source = private_resolver_path(&s.state_id)
        .unwrap()
        .to_string_lossy()
        .into_owned();

    assert!(
        a.windows(3)
            .any(|w| w[0] == "--ro-bind" && w[1] == source && w[2] == target),
        "private resolver was not bound to {target}: {a:?}"
    );
    assert!(
        target == "/etc/resolv.conf"
            || !a
                .windows(3)
                .any(|w| { w[0] == "--ro-bind" && w[1] == source && w[2] == "/etc/resolv.conf" }),
        "private resolver still targets the symlink: {a:?}"
    );
}
/// Apply bind mounts after tmpfs and device mounts so they remain accessible.
/// This prevents /tmp from hiding the X11 socket.
#[test]
fn binds_come_after_the_skeleton() {
    let plan = launch_plan_fixture();
    assert_eq!(
        &plan.bwrap[plan.bwrap.len() - 12..],
        [
            "--bind",
            "/",
            "/",
            "--ro-bind-try",
            "/sys/fs/cgroup",
            "/sys/fs/cgroup",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--tmpfs",
            "/tmp"
        ]
    );
    let args = plan.lower();
    let mounts_start = at(&args, "bwrap") + plan.bwrap.len();
    assert_eq!(
        &args[mounts_start..mounts_start + plan.mounts.len()],
        plan.mounts.as_slice()
    );
    assert_eq!(
        effective_mount(&plan.mounts, "/tmp"),
        Some(("--bind", "/tmp", "/tmp"))
    );
    assert!(effective_mount(&plan.mounts, "/dev").is_none());
    // Re-applied after every overlay, so a preset binding `/sys` cannot undo it.
    assert_eq!(
        plan.mounts[plan.mounts.len() - 3..],
        ["--ro-bind-try", "/sys/fs/cgroup", "/sys/fs/cgroup"]
    );
    assert!(effective_mount(&plan.mounts, "/proc").is_none());
}

/// Include the command's sandbox presets even when the project selects another preset.
/// For example, the Claude Code command requires access to ~/.claude.
#[test]
fn a_command_brings_its_own_presets() {
    let cfg = Config::default();
    let s = SessionCfg {
        name: "a".into(),
        project: "p".into(),
        command: "claude".into(),
        sandbox: vec!["codex".into()],
        ..Default::default()
    };
    let p = ProjectCfg::at("p", "/tmp");
    let t = crate::presets::table();
    let names: Vec<&str> = presets_for(&cfg, &s, &p, &t)
        .unwrap()
        .iter()
        .map(|pr| pr.name.as_str())
        .collect();
    assert!(names.contains(&"claude"), "no claude preset in {names:?}");
    assert!(names.contains(&"codex"), "no codex preset in {names:?}");
}

#[test]
fn worker_identity_is_exported_to_the_sandbox() {
    let cfg = Config::default();
    let s = SessionCfg {
        name: "parent-worker".into(),
        project: "p".into(),
        command: "bash".into(),
        sandbox: Vec::new(),
        worker: true,
        task_id: "task-7".into(),
        daemon_token: Some("worker-secret".into()),
        ..Default::default()
    };
    let p = ProjectCfg::at("p", "/tmp");
    let a = build_argv(&cfg, &s, &p).expect("worker sandbox argv");
    assert!(
        a.windows(3)
            .any(|w| { w[0] == "--setenv" && w[1] == "SLOPWORLD_TASK_ID" && w[2] == "task-7" })
    );
    assert!(
        a.windows(3)
            .any(|w| { w[0] == "--setenv" && w[1] == "SLOPD_TOKEN" && w[2] == "worker-secret" })
    );
    assert!(
        a.windows(3).any(|w| {
            w[0] == "--setenv" && w[1] == "SLOPD_URL" && w[2] == "http://127.0.0.1:7717"
        })
    );
    assert!(a.windows(2).any(|w| w[0] == "--tcp-ns" && w[1] == "7717"));
    assert!(!a.contains(&"--map-host-loopback".into()));
    assert!(a.contains(&"--share-net".into()));
}

/// SW-292: slopd's tmux server and the root config are host control. A worker never gets
/// them, whichever preset asks; an agent that is no worker does. The SlopWorld control switch
/// mounts neither for anyone (SW-748): it gives the agent's own token a role instead.
#[test]
fn workers_never_get_host_control_binds() {
    let Some(root) = crate::test_support::isolated_with_env(|command, root| {
        command
            .env("TMUX_TMPDIR", root)
            .env("SLOPD_CONFIG_ROOT", root.join("config"))
            .env_remove("SLOPD_ENDPOINT");
    }) else {
        return;
    };
    let socket_dir = root.join(format!("tmux-{}", nix::unistd::getuid().as_raw()));
    std::fs::create_dir_all(&socket_dir).unwrap();
    let host_socket = socket_dir.join(crate::tmux::tmux_socket());
    std::fs::write(&host_socket, "socket fixture").unwrap();
    for path in [Config::path_in_use(), crate::endpoint::path()] {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "fixture").unwrap();
    }
    let config_file = Config::path_in_use().to_string_lossy().into_owned();
    let host_socket = host_socket.to_string_lossy().into_owned();
    let table = crate::test_support::table_with([SandboxPreset {
        name: "template-control".into(),
        tmux: true,
        daemon_config: true,
        ..Default::default()
    }]);
    let project = ProjectCfg::at("p", "/tmp");
    let mut cfg = Config::default();
    cfg.defaults.allow.insert("slopworld".into(), true);
    let plan = |worker: bool, sandbox: &[&str]| {
        let session = SessionCfg {
            name: "a".into(),
            project: "p".into(),
            cmd: Some("true".into()),
            worker,
            sandbox: sandbox.iter().map(|name| (*name).to_string()).collect(),
            ..Default::default()
        };
        crate::sandbox::build_plan(
            &cfg,
            &session,
            &project,
            &crate::sandbox::presets_for(&cfg, &session, &project, &table).unwrap(),
            &crate::worktrees::Store::default(),
            &Environment::inherited(),
        )
        .unwrap()
        .mounts
    };
    let preset = plan(false, &["template-control"]);
    assert!(preset.contains(&host_socket), "{preset:?}");
    assert!(preset.contains(&config_file), "{preset:?}");
    for mounts in [
        plan(false, &[]),
        plan(true, &[]),
        plan(true, &["template-control"]),
    ] {
        assert!(!mounts.contains(&host_socket), "{mounts:?}");
        assert!(!mounts.contains(&config_file), "{mounts:?}");
    }
}

/// tmux reports a pane's argv as `pane_start_command`, and `/proc/PID/cmdline` is
/// world-readable: the agent token must reach bwrap through a descriptor instead.
#[tokio::test]
async fn launch_argv_never_carries_the_agent_token() {
    let Some(_root) = crate::test_support::isolated() else {
        return;
    };
    let cfg = Config::default();
    let s = SessionCfg {
        name: "agent".into(),
        project: "p".into(),
        command: "bash".into(),
        state_id: "token-test".into(),
        allow: [("forges".to_string(), true), ("secrets".to_string(), true)].into(),
        daemon_token: Some("agent-secret-token".into()),
        ..Default::default()
    };
    let p = ProjectCfg::at("p", "/tmp");
    let host = Environment::inherited_with(&[
        ("GH_TOKEN", "ghp_host_secret"),
        ("PGPASSWORD", "pg-host-secret"),
        ("LANG", "C.UTF-8-host-lang"),
    ]);
    let plan = crate::sandbox::build_plan(
        &cfg,
        &s,
        &p,
        &presets_for(&cfg, &s, &p, &crate::presets::table()).unwrap(),
        &crate::worktrees::Store::default(),
        &host,
    )
    .unwrap();
    let argv = plan.lower();
    for secret in [
        "agent-secret-token",
        "ghp_host_secret",
        "pg-host-secret",
        "C.UTF-8-host-lang",
    ] {
        assert!(
            argv.iter().all(|arg| !arg.contains(secret)),
            "{secret} in launch argv: {argv:?}"
        );
        assert!(!plan.render_line().contains(secret));
    }
    let setenv: Vec<&str> = argv
        .windows(2)
        .filter(|w| w[0] == "--setenv")
        .map(|w| w[1].as_str())
        .collect();
    assert_eq!(
        setenv,
        [
            "HOME",
            "SLOPWORLD_SESSION",
            "SLOPWORLD_PROJECT",
            "TERM",
            "COLORTERM",
            "LESSUTFCHARDEF"
        ]
    );

    let secrets = plan.secrets.as_ref().expect("launch secrets");
    let path = secrets.path.to_string_lossy().into_owned();
    let bwrap = at(&argv, "bwrap");
    assert_eq!(argv[bwrap - 1], path);
    assert_eq!(argv[bwrap - 5], "/bin/sh");
    let fixed = at(&argv, "LESSUTFCHARDEF");
    assert_eq!(&argv[fixed + 2..fixed + 4], ["--args", "3"]);

    let pairs: Vec<(&str, &str)> = secrets
        .args
        .chunks(3)
        .map(|c| (c[1].as_str(), c[2].as_str()))
        .collect();
    assert!(pairs.contains(&("GH_TOKEN", "ghp_host_secret")));
    assert!(pairs.contains(&("PGPASSWORD", "pg-host-secret")));
    assert!(pairs.contains(&("LANG", "C.UTF-8-host-lang")));
    assert_eq!(pairs.last(), Some(&("SLOPD_TOKEN", "agent-secret-token")));

    std::fs::create_dir_all(secrets.path.parent().unwrap()).unwrap();
    secrets.write().await.unwrap();
    use std::os::unix::fs::PermissionsExt;
    let meta = std::fs::metadata(&secrets.path).unwrap();
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    let written = std::fs::read(&secrets.path).unwrap();
    assert!(
        written
            .windows(b"GH_TOKEN\0ghp_host_secret\0".len())
            .any(|w| w == b"GH_TOKEN\0ghp_host_secret\0")
    );
    assert!(written.ends_with(b"--setenv\0SLOPD_TOKEN\0agent-secret-token\0"));
    assert!(!format!("{secrets:?}").contains("agent-secret-token"));
    secrets.discard();
    secrets.discard();
    assert!(!secrets.path.exists());
}

/// Check protected paths when resolving preset mounts as well as during validation.
#[test]
fn a_preset_asking_for_the_world_does_not_get_it() {
    let home = dirs::home_dir().map(|h| h.to_string_lossy().into_owned());
    let mut asked = vec!["/".to_string(), "/usr".to_string()];
    asked.extend(home);
    asked.push(Config::path_in_use().to_string_lossy().into_owned());

    let preset = SandboxPreset {
        ro: asked,
        ..Default::default()
    };
    let out = paths(&preset.ro, &Environment::inherited());
    assert_eq!(out, vec!["/usr".to_string()], "got {out:?}");
}

#[cfg(unix)]
#[test]
fn relative_preset_sources_cannot_change_meaning_in_the_project_directory() {
    let Some(root) = crate::test_support::isolated_with_env(|command, root| {
        let daemon = root.join("daemon");
        std::fs::create_dir_all(daemon.join("exposed")).unwrap();
        command.current_dir(daemon);
    }) else {
        return;
    };
    let project = root.join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::os::unix::fs::symlink(dirs::home_dir().unwrap(), project.join("exposed")).unwrap();
    // The daemon sees a harmless directory, but the launch cwd would expose home.
    assert!(crate::sandbox::refused("exposed").is_none());
    assert!(crate::sandbox::refused(&project.join("exposed").to_string_lossy()).is_some());
    let preset = SandboxPreset {
        name: "relative-source".into(),
        ro: vec!["exposed".into()],
        rw: vec!["exposed".into()],
        dev: vec!["exposed".into()],
        ..Default::default()
    };
    let environment = Environment::inherited();
    assert!(paths(&preset.ro, &environment).is_empty());
    assert!(paths(&preset.rw, &environment).is_empty());
    assert!(paths(&preset.dev, &environment).is_empty());
    let session = SessionCfg {
        name: "agent".into(),
        project: "repo".into(),
        cmd: Some("true".into()),
        sandbox: vec![preset.name.clone()],
        ..Default::default()
    };
    let table = crate::test_support::table_with([preset]);
    let project = ProjectCfg::at("repo", project.to_string_lossy().into_owned());
    let error = build_argv_in(&Config::default(), &session, &project, &table).unwrap_err();
    assert!(format!("{error:#}").contains("must be absolute after expansion"));
}
fn layered_fixture(name: &str) -> (std::path::PathBuf, String, String, Vec<String>) {
    let root = std::env::temp_dir().join(format!("slopd-{name}-{}", uuid::Uuid::new_v4()));
    let config = root.join("config");
    std::fs::create_dir_all(config.join("projects")).unwrap();
    let config_path = config.to_string_lossy().into_owned();
    let private = config.join("projects").to_string_lossy().into_owned();
    let preset = SandboxPreset {
        name: "layered".into(),
        rw: vec![config_path.clone()],
        private: vec![private.clone()],
        ..Default::default()
    };
    let session = SessionCfg {
        name: "a".into(),
        state_id: "a".into(),
        project: "p".into(),
        cmd: Some("true".into()),
        sandbox: vec![preset.name.clone()],
        ..Default::default()
    };
    let table = crate::test_support::table_with([preset]);
    let project = ProjectCfg::at("p", "/tmp");
    let argv = build_argv_in(&Config::default(), &session, &project, &table).expect("sandbox argv");
    (root, config_path, private, argv)
}

/// A private directory nested in a shared read-write mount lands after it.
/// bwrap applies mounts in order, so the sandbox uses the private copy there
/// while siblings remain the host's files.
#[test]
fn a_private_bind_nested_in_a_shared_mount_lands_last() {
    let (root, config, private, a) = layered_fixture("nested-private");
    let shared_at = a
        .iter()
        .rposition(|x| x == &config)
        .expect("no shared bind");
    let copy = private_path("a", &private)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let copy_at = at(&a, &copy);
    assert_eq!(a[copy_at + 1], private, "copy lands at the private path");
    assert!(
        copy_at > shared_at,
        "the shared mount would hide the private copy"
    );
    drop(std::fs::remove_dir_all(root));
}

/// Mount shared credentials after the private directory that contains them.
/// Mounting them first would send credential updates to the session's copy instead of the host file.
#[test]
fn a_shared_file_lands_on_top_of_the_private_copy_it_sits_in() {
    let root = std::env::temp_dir().join(format!("slopd-shared-top-{}", uuid::Uuid::new_v4()));
    let config = root.join("config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(config.join("token.json"), "token").unwrap();
    let private = config.to_string_lossy().into_owned();
    let token = config.join("token.json").to_string_lossy().into_owned();
    let preset = SandboxPreset {
        name: "credentials".into(),
        private: vec![private.clone()],
        shared: vec![token.clone()],
        ..Default::default()
    };
    let session = SessionCfg {
        name: "a".into(),
        state_id: "a".into(),
        project: "p".into(),
        cmd: Some("true".into()),
        sandbox: vec![preset.name.clone()],
        ..Default::default()
    };
    let table = crate::test_support::table_with([preset]);
    let project = ProjectCfg::at("p", "/tmp");
    let a = build_argv_in(&Config::default(), &session, &project, &table).expect("sandbox argv");
    let copy = private_path("a", &private)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let private_at = at(&a, &copy);
    let shared_at = a.iter().rposition(|x| x == &token).expect("no shared bind");
    assert!(
        shared_at > private_at,
        "the copy is mounted over the credential it was supposed to expose"
    );
    drop(std::fs::remove_dir_all(root));
}

/// Share only files that pass the path guard.
/// A shared directory could let the sandbox change `settings.json`, including hooks that run commands on the host.
/// Enforce the file restriction for all shared mounts.
#[test]
fn only_a_file_is_ever_shared() {
    let root = std::env::temp_dir().join(format!("slopd-shared-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&root));
    std::fs::create_dir_all(root.join("dir")).unwrap();
    std::fs::write(root.join("creds.json"), "token").unwrap();

    let file = root.join("creds.json").to_string_lossy().into_owned();
    let mut t = Table::builtins();
    t.sandbox.push(SandboxPreset {
        name: "t".into(),
        private: vec![root.to_string_lossy().into_owned()],
        shared: vec![file.clone()],
        ..Default::default()
    });

    let p = ProjectCfg::at("p", "/tmp");
    let s = SessionCfg {
        name: "a".into(),
        project: "p".into(),
        // Exercise this preset without the default command's host credentials.
        cmd: Some("true".into()),
        sandbox: vec!["t".into()],
        ..Default::default()
    };
    assert_eq!(
        shared_binds(
            &presets_for(&Config::default(), &s, &p, &t).unwrap(),
            &crate::desktop::Environment::inherited()
        ),
        vec![file],
        "the valid shared file did not get through"
    );

    let invalid = SandboxPreset {
        name: "invalid".into(),
        private: vec![root.to_string_lossy().into_owned()],
        shared: vec![root.join("dir").to_string_lossy().into_owned()],
        ..Default::default()
    };
    let error = validate_preset(&invalid, &Table::default())
        .unwrap_err()
        .to_string();
    assert!(error.contains("not a regular file"), "{error}");
    drop(std::fs::remove_dir_all(&root));
}
#[test]
fn env_patterns_match_whole_names() {
    for (pattern, name, hit) in [
        ("GH_TOKEN", "GH_TOKEN", true),
        ("GH_TOKEN", "GH_TOKENS", false),
        ("*_TOKEN", "GH_TOKEN", true),
        ("*_TOKEN", "TOKEN", false),
        ("*_TOKEN", "GH_TOKEN_FILE", false),
        ("*_TOKEN_*", "TF_TOKEN_app_example_com", true),
        ("AWS_*", "AWS_", true),
        ("AWS_*", "MY_AWS_KEY", false),
        ("*PASSWORD*", "PGPASSWORD", true),
        ("*PASSWORD*", "PASSWORD", true),
        ("A*B*B", "AxBB", true),
        ("A*B*B", "AB", false),
        ("*", "ANYTHING", true),
    ] {
        assert_eq!(env_matches(pattern, name), hit, "{pattern} vs {name}");
    }
}

#[test]
fn a_later_preset_re_exposes_a_hidden_variable() {
    let hide = SandboxPreset {
        name: "hide".into(),
        hide_env: vec!["*_TOKEN".into()],
        ..Default::default()
    };
    let expose = SandboxPreset {
        name: "gh".into(),
        env: vec!["GH_TOKEN".into()],
        ..Default::default()
    };
    assert!(inherits("EDITOR", &[&hide]));
    assert!(!inherits("GH_TOKEN", &[&hide]));
    assert!(inherits("GH_TOKEN", &[&hide, &expose]));
    assert!(!inherits("GITHUB_TOKEN", &[&hide, &expose]));
    // Order matters as for paths: a later hide wins over an earlier re-expose.
    assert!(!inherits("GH_TOKEN", &[&expose, &hide]));
}

#[test]
fn slopd_service_and_credential_variables_are_never_inherited() {
    let open = SandboxPreset {
        name: "open".into(),
        env: vec!["*".into()],
        ..Default::default()
    };
    for name in [
        "SLOPD_TOKEN",
        "SLOPD_URL",
        "NOTIFY_SOCKET",
        "INVOCATION_ID",
        "TMUX",
        "HOME",
        "TERM",
        "SLOPWORLD_SESSION",
    ] {
        assert!(!inherits(name, &[&open]), "{name}");
    }
}

#[test]
fn the_host_environment_is_inherited_without_hidden_variables() {
    let cfg = Config::default();
    let s = SessionCfg::named("a").in_project("p");
    let p = ProjectCfg::at("p", "/tmp");
    let host = Environment::inherited_with(&[
        ("SW_TEST_EDITOR", "vi"),
        ("SW_TEST_TOKEN", "secret"),
        ("NOTIFY_SOCKET", "/run/systemd/notify"),
    ]);
    let table = Table::builtins();
    let refs =
        crate::sandbox::presets_with_environment(&cfg, &s, &p, &table, &host).expect("presets");
    let names: Vec<&str> = host
        .text_vars()
        .map(|(name, _)| name)
        .filter(|name| inherits(name, &refs))
        .collect();
    assert!(names.contains(&"SW_TEST_EDITOR"), "{names:?}");
    assert!(!names.contains(&"SW_TEST_TOKEN"), "{names:?}");
    assert!(!names.contains(&"NOTIFY_SOCKET"), "{names:?}");
}

/// The environment is built from the inherited one; terminal values are the launch's own.
#[test]
fn the_environment_is_declared() {
    let a = argv();
    assert!(a.contains(&"--clearenv".to_string()));

    let term = at(&a, "TERM");
    assert_eq!(a[term - 1], "--setenv");
    assert_eq!(a[term + 1], PANE_TERM);

    let less = at(&a, "LESSUTFCHARDEF");
    assert_eq!(a[less - 1], "--setenv");
    assert_eq!(a[less + 1], crate::sandbox::pane_less_utfchardef());

    assert!(a.contains(&"PATH".to_string()));
}

#[test]
fn agent_shell_overrides_the_host_shell() {
    let mut cfg = Config::default();
    let s = SessionCfg::named("a").in_project("p");
    let p = ProjectCfg::at("p", "/tmp");

    for name in ["bash", "sh"] {
        cfg.defaults.agent_shell = name.into();
        let expected = crate::sandbox::agent_shell_path(&cfg).expect("agent shell path");
        let a = build_argv(&cfg, &s, &p).expect("sandbox argv");
        let shells = a
            .windows(3)
            .filter(|w| w[0] == "--setenv" && w[1] == "SHELL")
            .map(|w| w[2].as_str())
            .collect::<Vec<_>>();
        assert_eq!(shells, [expected.as_str()], "agent shell {name}");
    }
}

#[test]
fn the_primary_project_keeps_its_configured_path() {
    let a = argv();
    assert!(
        a.windows(3)
            .any(|w| w[0] == "--bind" && w[1] == "/tmp" && w[2] == "/tmp"),
        "primary project not mounted at its configured path: {a:?}"
    );
    assert!(
        !a.iter().any(|arg| arg == "/mnt/p"),
        "removed project alias survived: {a:?}"
    );
    assert!(
        a.windows(2).any(|w| w[0] == "--chdir" && w[1] == "/tmp"),
        "cwd not set to the configured project path: {a:?}"
    );
}

#[test]
fn an_extra_mount_appears_in_the_argv() {
    use crate::config::{Mount, MountMode};

    let mut cfg = Config::default();
    cfg.projects.push(ProjectCfg::at("main", "/tmp"));
    cfg.projects.push(ProjectCfg::at("lib", "/tmp"));
    let s = SessionCfg::named("a").in_project("main");
    let p = ProjectCfg {
        name: "main".into(),
        dir: "/tmp".into(),
        mounts: vec![Mount {
            from: "/usr".into(),
            to: "/mnt/lib".into(),
            mode: MountMode::Ro,
        }],
        ..Default::default()
    };
    let a = build_argv(&cfg, &s, &p).expect("mounted sandbox argv");

    assert!(
        a.windows(3)
            .any(|w| w[0] == "--bind" && w[1] == "/tmp" && w[2] == "/tmp"),
        "primary project not at its configured path: {a:?}"
    );
    assert!(
        a.windows(3)
            .any(|w| w[0] == "--ro-bind" && w[1] == "/usr" && w[2] == "/mnt/lib"),
        "lib mount not at /mnt/lib: {a:?}"
    );
    assert!(
        a.windows(2).any(|w| w[0] == "--chdir" && w[1] == "/tmp"),
        "cwd not the configured project path: {a:?}"
    );
}

#[test]
fn a_relative_mount_destination_is_under_the_project_directory() {
    use crate::config::{Mount, MountMode};

    let cfg = Config::default();
    let s = SessionCfg::named("a").in_project("main");
    let p = ProjectCfg {
        name: "main".into(),
        dir: "/tmp".into(),
        mounts: vec![Mount {
            from: "/usr".into(),
            to: "vendor".into(),
            mode: MountMode::Ro,
        }],
        ..Default::default()
    };
    let a = build_argv(&cfg, &s, &p).expect("relative mount destination");

    assert!(
        a.windows(3)
            .any(|w| w[0] == "--ro-bind" && w[1] == "/usr" && w[2] == "/tmp/vendor"),
        "relative mount did not use the project directory: {a:?}"
    );
}

#[test]
fn sandbox_rejects_unsafe_project_names() {
    let cfg = Config::default();
    let s = SessionCfg::named("a").in_project("../escape");
    let p = ProjectCfg::at("../escape", "/tmp");

    let error = build_argv(&cfg, &s, &p).unwrap_err().to_string();
    assert!(error.contains("path component"), "{error}");
}

#[test]
fn mounting_the_primary_project_ro_overrides_its_mode() {
    use crate::config::{Mount, MountMode};

    let cfg = Config::default();
    let s = SessionCfg::named("a").in_project("p");
    let p = ProjectCfg {
        name: "p".into(),
        dir: "/tmp".into(),
        mounts: vec![Mount {
            from: "/tmp".into(),
            to: "/tmp".into(),
            mode: MountMode::Ro,
        }],
        ..Default::default()
    };
    let a = build_argv(&cfg, &s, &p).expect("ro primary argv");

    assert_eq!(
        effective_mount(&a, "/tmp"),
        Some(("--ro-bind", "/tmp", "/tmp"))
    );
}

/// SW-570: the sandbox is a nudge against accidents, not a wall against a deliberate
/// agent, so `.git` stays writable as the checkout: agents install hooks
/// (`pre-commit install`) and run `git config --local`.
#[test]
fn git_hooks_and_config_stay_writable_with_the_checkout() {
    let root = crate::test_support::fixture("git-writable");
    let repo = root.join("repo");
    std::fs::create_dir(&repo).unwrap();
    crate::test_support::run_git(&repo, &["init", "-q"]);
    let dir = repo.to_string_lossy().into_owned();
    let p = ProjectCfg::at("p", &dir);
    let a = build_argv(
        &Config::default(),
        &SessionCfg::named("a").in_project("p"),
        &p,
    )
    .unwrap();
    for path in ["hooks/pre-commit", "config", "HEAD"] {
        assert_eq!(
            effective_mount(&a, &format!("{dir}/.git/{path}")),
            Some(("--bind", dir.as_str(), dir.as_str())),
            "{a:?}"
        );
    }
}

#[test]
fn persistent_tmp_is_bound_from_the_agent_state_tree() {
    let cfg = Config::default();
    let s = SessionCfg {
        name: "a".into(),
        state_id: "persistent-tmp-test".into(),
        project: "p".into(),
        persistent_tmp: true,
        ..Default::default()
    };
    let p = ProjectCfg::at("p", "/tmp");
    let a = build_argv(&cfg, &s, &p).expect("persistent tmp sandbox argv");
    let source = persistent_tmp_path(&s)
        .unwrap()
        .to_string_lossy()
        .to_string();
    assert_eq!(
        effective_mount(&a, "/tmp"),
        Some(("--bind", source.as_str(), "/tmp"))
    );
}

#[test]
fn persistent_tmp_keeps_a_project_under_tmp_mounted() {
    // Temporary projects live under /tmp; the persistent /tmp must not hide them.
    let cfg = Config::default();
    let s = SessionCfg {
        name: "a".into(),
        state_id: "persistent-tmp-project-test".into(),
        project: "p".into(),
        persistent_tmp: true,
        ..Default::default()
    };
    let p = ProjectCfg::at("p", "/tmp/scratch-project");
    let a = build_argv(&cfg, &s, &p).expect("persistent tmp sandbox argv");
    assert_eq!(
        effective_mount(&a, "/tmp/scratch-project/src"),
        Some(("--bind", "/tmp/scratch-project", "/tmp/scratch-project"))
    );
}

// Later mounts at an ancestor hide earlier mounts at a descendant target.
fn effective_mount<'a>(args: &'a [String], target: &str) -> Option<(&'a str, &'a str, &'a str)> {
    args.windows(3)
        .rfind(|w| {
            matches!(w[0].as_str(), "--bind" | "--ro-bind" | "--dev-bind")
                && std::path::Path::new(target).starts_with(&w[2])
        })
        .map(|w| (w[0].as_str(), w[1].as_str(), w[2].as_str()))
}

#[test]
fn persistent_tmp_preserves_preset_sockets_and_private_overlays() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    let socket = root.join("display.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let private = root.join("private-dir");
    std::fs::create_dir(&private).unwrap();
    let session = SessionCfg {
        name: "agent".into(),
        state_id: uuid::Uuid::new_v4().to_string(),
        cmd: Some("true".into()),
        persistent_tmp: true,
        sandbox: vec!["tmp-fixture".into()],
        ..Default::default()
    };
    let table = crate::test_support::table_with([SandboxPreset {
        name: "tmp-fixture".into(),
        ro: vec![
            socket.to_str().unwrap().into(),
            private.to_str().unwrap().into(),
        ],
        private: vec![private.to_str().unwrap().into()],
        ..Default::default()
    }]);
    let project = ProjectCfg::at("repo", root.to_str().unwrap());
    let cfg = Config::default();
    let presets = presets_for(&cfg, &session, &project, &table).unwrap();
    crate::sandbox::network::prepare(
        &cfg,
        &session,
        &project,
        &presets,
        &crate::desktop::Environment::inherited(),
    )
    .unwrap();
    let plan = crate::sandbox::build_plan(
        &cfg,
        &session,
        &project,
        &presets,
        &crate::worktrees::Store::default(),
        &Environment::inherited(),
    )
    .unwrap();
    assert_eq!(
        effective_mount(&plan.mounts, socket.to_str().unwrap()),
        Some((
            "--ro-bind",
            socket.to_str().unwrap(),
            socket.to_str().unwrap()
        ))
    );
    assert_eq!(
        effective_mount(&plan.mounts, private.to_str().unwrap()),
        Some((
            "--bind",
            private_path(&session.state_id, private.to_str().unwrap())
                .unwrap()
                .to_str()
                .unwrap(),
            private.to_str().unwrap()
        ))
    );
    drop(listener);
}

#[test]
fn explicit_host_dns_supports_regular_and_symlinked_resolver_layouts() {
    let state_id = uuid::Uuid::new_v4().to_string();
    let dns = DnsConfig::Servers {
        servers: vec!["1.1.1.1".parse().unwrap()],
    };
    let source = private_resolver_path(&state_id)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    for layout in [None, Some("/run/resolver/real.conf".into())] {
        let target = layout.clone().unwrap_or_else(|| "/etc/resolv.conf".into());
        assert_eq!(
            mounts::resolver_bind_to(NetworkMode::Host, &dns, &state_id, layout),
            Some(mounts::ResolverBind {
                source: source.clone(),
                target,
                cover: None,
            })
        );
    }
}

/// systemd-resolved replaces its resolv.conf by rename on every DNS change, which detaches
/// a bind on that file in every running sandbox. The generated resolver must sit in a tmpfs
/// over the service's directory, never on the host file itself (SW-257).
#[test]
fn generated_resolver_covers_a_service_owned_directory() {
    let state_id = uuid::Uuid::new_v4().to_string();
    let servers = DnsConfig::Servers {
        servers: vec!["1.1.1.1".parse().unwrap()],
    };
    let source = private_resolver_path(&state_id)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    for target in [
        "/run/systemd/resolve/stub-resolv.conf",
        "/run/systemd/resolve/resolv.conf",
        "/run/NetworkManager/resolv.conf",
    ] {
        for (network, dns) in [
            (NetworkMode::Private, &DnsConfig::Resolved),
            (NetworkMode::Private, &servers),
            (NetworkMode::Host, &servers),
        ] {
            let bind = mounts::resolver_bind_to(network, dns, &state_id, Some(target.into()))
                .expect("a generated resolver");
            assert_eq!(bind.source, source);
            assert_eq!(bind.target, target);
            assert_eq!(
                bind.cover.as_deref(),
                std::path::Path::new(target)
                    .parent()
                    .and_then(std::path::Path::to_str),
                "{network:?} resolver on {target} must cover its directory"
            );
            let mut args = Vec::new();
            mounts::push_resolver(&mut args, &bind);
            let tmpfs = args.iter().position(|arg| arg == "--tmpfs");
            let file = args.iter().position(|arg| arg == "--ro-bind");
            assert!(
                tmpfs.is_some() && tmpfs < file,
                "the directory tmpfs must precede the file bind: {args:?}"
            );
        }
    }
    // Directories shared with everything else are never covered.
    for target in ["/etc/resolv.conf", "/run/resolv.conf"] {
        let bind = mounts::resolver_bind_to(
            NetworkMode::Private,
            &DnsConfig::Resolved,
            &state_id,
            Some(target.into()),
        )
        .unwrap();
        assert_eq!(bind.cover, None, "{target}");
    }
    // The host's own stub keeps resolved's directory (and its varlink socket) visible.
    let host = mounts::resolver_bind_to(
        NetworkMode::Host,
        &DnsConfig::Resolved,
        &state_id,
        Some("/run/systemd/resolve/stub-resolv.conf".into()),
    )
    .unwrap();
    assert_eq!(host.cover, None);
}

#[test]
fn workspace_and_persistent_tmp_do_not_hide_debug_sockets() {
    let Some(root) = crate::test_support::isolated_with_env(|command, root| {
        command.env("TMUX_TMPDIR", root);
    }) else {
        return;
    };
    let socket_dir = root.join(format!("tmux-{}", nix::unistd::getuid().as_raw()));
    std::fs::create_dir_all(&socket_dir).unwrap();
    std::fs::write(
        socket_dir.join(crate::tmux::tmux_socket()),
        "socket fixture",
    )
    .unwrap();
    std::fs::write(socket_dir.join("default"), "personal socket fixture").unwrap();
    let cfg = Config::default();
    let session = SessionCfg {
        name: "a".into(),
        state_id: uuid::Uuid::new_v4().to_string(),
        project: "p".into(),
        persistent_tmp: true,
        cmd: Some("true".into()),
        sandbox: vec!["debug-fixture".into()],
        ..Default::default()
    };
    let table = crate::test_support::table_with([SandboxPreset {
        name: "debug-fixture".into(),
        tmux: true,
        ..Default::default()
    }]);
    let project = ProjectCfg::at("p", "/tmp");
    let plan = crate::sandbox::build_plan(
        &cfg,
        &session,
        &project,
        &crate::sandbox::presets_for(&cfg, &session, &project, &table).unwrap(),
        &crate::worktrees::Store::default(),
        &Environment::inherited(),
    )
    .unwrap();
    assert_eq!(
        effective_mount(&plan.mounts, "/tmp"),
        Some((
            "--bind",
            persistent_tmp_path(&session).unwrap().to_str().unwrap(),
            "/tmp"
        ))
    );
    let guest_dir = format!("/tmp/tmux-{}", nix::unistd::getuid().as_raw());
    let guest_socket = format!("{guest_dir}/{}", crate::tmux::tmux_socket());
    let host_socket = socket_dir.join(crate::tmux::tmux_socket());
    assert_eq!(
        effective_mount(&plan.mounts, &guest_socket),
        Some((
            "--ro-bind",
            host_socket.to_str().unwrap(),
            guest_socket.as_str()
        ))
    );
    assert!(
        plan.mounts
            .windows(4)
            .any(|w| w == ["--perms", "0700", "--dir", guest_dir.as_str()])
    );
    assert!(
        !plan
            .mounts
            .iter()
            .any(|arg| arg == socket_dir.to_str().unwrap()),
        "the host socket directory is not a mount source"
    );
    let personal = format!("{guest_dir}/default");
    assert_ne!(
        effective_mount(&plan.mounts, &personal).map(|(_, source, _)| source),
        Some(socket_dir.to_str().unwrap())
    );
    let args = plan.lower();
    let skeleton_end = at(&args, "bwrap") + plan.bwrap.len();
    assert_eq!(
        &args[skeleton_end..skeleton_end + plan.mounts.len()],
        plan.mounts.as_slice()
    );
    let environment_start = skeleton_end + plan.mounts.len();
    assert_eq!(
        &args[environment_start..environment_start + plan.environment.len()],
        plan.environment.as_slice()
    );
    assert_eq!(args[environment_start + plan.environment.len()], "--");
}

#[test]
fn stale_template_proc_overlay_cannot_replace_the_pid_namespace_proc() {
    let session = SessionCfg {
        name: "worker".into(),
        cmd: Some("true".into()),
        sandbox: vec!["old-debug".into()],
        ..Default::default()
    };
    let table = crate::test_support::table_with([crate::presets::SandboxPreset {
        name: "old-debug".into(),
        ro: vec!["/proc".into()],
        ..Default::default()
    }]);
    let root = crate::test_support::fixture("proc-overlay");
    let project = ProjectCfg::at("repo", root.to_string_lossy());
    let argv = build_argv_in(&Config::default(), &session, &project, &table).unwrap();
    let overlay = argv
        .windows(3)
        .position(|w| w == ["--ro-bind", "/proc", "/proc"])
        .unwrap();
    let restored = argv
        .windows(2)
        .rposition(|w| w == ["--proc", "/proc"])
        .unwrap();
    assert!(restored > overlay);
}

#[test]
fn image_import_mount_is_private_read_only_and_wins_over_project_overlays() {
    let root = crate::test_support::fixture("image-mount");
    let session = SessionCfg::named("image-agent").in_project("p");
    let project = ProjectCfg {
        name: "p".into(),
        dir: root.to_string_lossy().into_owned(),
        mounts: vec![crate::config::Mount {
            from: root.to_string_lossy().into_owned(),
            to: crate::sandbox::images::GUEST.into(),
            mode: crate::config::MountMode::Rw,
        }],
        ..Default::default()
    };
    let plan = crate::sandbox::build_plan(
        &Config::default(),
        &session,
        &project,
        &crate::sandbox::presets_for(
            &Config::default(),
            &session,
            &project,
            &crate::presets::table(),
        )
        .unwrap(),
        &crate::worktrees::Store::default(),
        &Environment::inherited(),
    )
    .unwrap();
    let source = crate::sandbox::images::directory(&session).unwrap();
    assert_eq!(
        effective_mount(&plan.mounts, crate::sandbox::images::GUEST),
        Some((
            "--ro-bind",
            source.to_str().unwrap(),
            crate::sandbox::images::GUEST
        ))
    );
    let other = SessionCfg::named(session.name);
    assert_ne!(
        source,
        crate::sandbox::images::directory(&other).unwrap(),
        "reused names cannot inherit imports"
    );
}

#[test]
fn diagnostic_config_binds_include_sidecar_files_without_exposing_catalogs() {
    let Some(root) = crate::test_support::isolated_with_env(|command, root| {
        command
            .env("SLOPD_CONFIG_ROOT", root.join("config"))
            .env_remove("SLOPD_ENDPOINT");
    }) else {
        return;
    };
    let config = root.join("config");
    let sidecar = config.join("sidecar");
    std::fs::create_dir_all(sidecar.join("projects")).unwrap();
    let sidecar_config = sidecar.join("config.toml");
    let endpoint = sidecar.join("endpoints/local.toml");
    let remote = sidecar.join("endpoints/tank.toml");
    std::fs::create_dir_all(endpoint.parent().unwrap()).unwrap();
    let catalog = sidecar.join("projects/private.toml");
    for path in [&sidecar_config, &endpoint, &remote, &catalog] {
        std::fs::write(path, "fixture").unwrap();
    }
    let binds = policy::daemon_config_binds();
    assert_eq!(
        binds,
        [sidecar_config.to_string_lossy(), endpoint.to_string_lossy()]
    );
    std::fs::remove_file(&endpoint).unwrap();
    assert_eq!(
        policy::daemon_config_binds(),
        [sidecar_config.to_string_lossy()]
    );
}

#[test]
fn preset_aliases_cannot_expose_private_originals() {
    let root = crate::test_support::fixture("regression");
    let private = root.join("private");
    let alias = root.join("alias");
    let project = root.join("project");
    std::fs::create_dir_all(private.join("child")).unwrap();
    std::fs::create_dir(&project).unwrap();
    std::os::unix::fs::symlink(&private, &alias).unwrap();
    for kind in ["ro", "rw", "dev", "cache"] {
        let mut preset = SandboxPreset {
            name: "saved".into(),
            private: vec![private.to_string_lossy().into()],
            ..Default::default()
        };
        let sources = match kind {
            "ro" => &mut preset.ro,
            "rw" => &mut preset.rw,
            "dev" => &mut preset.dev,
            _ => &mut preset.cache,
        };
        sources.push(alias.to_string_lossy().into());
        let session = SessionCfg {
            name: "agent".into(),
            project: "repo".into(),
            cmd: Some("true".into()),
            sandbox: vec!["saved".into()],
            ..Default::default()
        };
        let table = crate::test_support::table_with([preset]);
        let project = ProjectCfg::at("repo", project.to_string_lossy());
        let error = build_argv_in(&Config::default(), &session, &project, &table).unwrap_err();
        assert!(
            error.to_string().contains("private preset state"),
            "{kind}: {error}"
        );
    }
}

#[test]
fn unmappable_private_roots_fail_the_plan_instead_of_dropping_the_overlay() {
    // A stale snapshot can predate validation that rejects `..` in private roots.
    let preset = SandboxPreset {
        private: vec!["/tmp/x/../y".into()],
        ..Default::default()
    };
    let session = SessionCfg {
        state_id: uuid::Uuid::new_v4().to_string(),
        ..Default::default()
    };
    let Err(error) = assemble_plan(BuildArgs {
        cfg: &Config::default(),
        s: &session,
        p: &ProjectCfg::default(),
        network: NetworkMode::default(),
        dns: &DnsConfig::default(),
        agent_shell: "/bin/sh",
        agent_argv: vec!["true".into()],
        presets: &[&preset],
        home: "/nonexistent-home",
        mounts: &[],
        worktrees: &Default::default(),
        environment: &Environment::inherited(),
    }) else {
        panic!("an unmappable private root must fail the plan");
    };
    assert!(
        error.to_string().contains("cannot map private path"),
        "{error}"
    );
}

#[test]
fn read_only_preset_paths_win_over_broader_writable_presets() {
    let fixture = crate::test_support::fixture("ro-under-rw");
    let parent = fixture.join("nuget");
    let plugins = parent.join("plugins");
    std::fs::create_dir_all(&plugins).unwrap();
    std::fs::create_dir(fixture.join("project")).unwrap();
    let (parent, plugins) = (
        parent.to_string_lossy().into_owned(),
        plugins.to_string_lossy().into_owned(),
    );
    let session = SessionCfg {
        name: "agent".into(),
        project: "repo".into(),
        cmd: Some("true".into()),
        sandbox: vec!["narrow".into(), "broad".into()],
        ..Default::default()
    };
    let table = crate::test_support::table_with([
        SandboxPreset {
            name: "narrow".into(),
            ro: vec![plugins.clone()],
            ..Default::default()
        },
        SandboxPreset {
            name: "broad".into(),
            rw: vec![parent.clone()],
            ..Default::default()
        },
    ]);
    let project = ProjectCfg::at(
        "repo",
        fixture.join("project").to_string_lossy().into_owned(),
    );
    let argv = build_argv_in(&Config::default(), &session, &project, &table).unwrap();
    assert_eq!(
        effective_mount(&argv, &plugins),
        Some(("--ro-bind", plugins.as_str(), plugins.as_str()))
    );
    assert_eq!(
        effective_mount(&argv, &format!("{parent}/other")),
        Some(("--bind", parent.as_str(), parent.as_str()))
    );
}

#[test]
fn reapplied_read_only_paths_never_follow_links_planted_in_the_writable_parent() {
    // An agent replaced the read-only child with a link to a sibling secret directory.
    let fixture = crate::test_support::fixture("ro-under-rw-link");
    let parent = fixture.join("nuget");
    let secret = fixture.join("secret");
    let nested = parent.join("real");
    std::fs::create_dir_all(secret.join("inner")).unwrap();
    std::fs::create_dir_all(nested.join("deeper")).unwrap();
    std::os::unix::fs::symlink("../secret", parent.join("plugins")).unwrap();
    std::os::unix::fs::symlink("../../secret", nested.join("link")).unwrap();
    std::fs::create_dir(fixture.join("project")).unwrap();
    let text = |path: std::path::PathBuf| path.to_string_lossy().into_owned();
    let (plugins, through, deeper) = (
        text(parent.join("plugins")),
        text(nested.join("link/inner")),
        text(nested.join("deeper")),
    );
    let parent = text(parent);
    let session = SessionCfg {
        name: "agent".into(),
        project: "repo".into(),
        cmd: Some("true".into()),
        sandbox: vec!["narrow".into(), "broad".into()],
        ..Default::default()
    };
    let table = crate::test_support::table_with([
        SandboxPreset {
            name: "narrow".into(),
            ro: vec![plugins.clone(), through.clone(), deeper.clone()],
            ..Default::default()
        },
        SandboxPreset {
            name: "broad".into(),
            rw: vec![parent.clone()],
            ..Default::default()
        },
    ]);
    let project = ProjectCfg::at(
        "repo",
        fixture.join("project").to_string_lossy().into_owned(),
    );
    let argv = build_argv_in(&Config::default(), &session, &project, &table).unwrap();
    for linked in [&plugins, &through] {
        assert_eq!(
            effective_mount(&argv, linked),
            Some(("--bind", parent.as_str(), parent.as_str())),
            "{linked} must stay under the writable parent"
        );
    }
    assert_eq!(
        effective_mount(&argv, &deeper),
        Some(("--ro-bind", deeper.as_str(), deeper.as_str()))
    );
}
