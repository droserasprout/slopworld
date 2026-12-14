use super::*;

fn ran(success: bool, line: &str) -> Probe {
    Probe::Ran {
        success,
        line: line.into(),
    }
}

fn apparmor() -> UsernsSysctls {
    UsernsSysctls {
        max_user_namespaces: Some(63_000),
        unprivileged_clone: None,
        apparmor_restrict: Some(1),
    }
}

#[test]
fn levels_serialize_as_the_wire_enum() {
    use crate::shared::protocol::enums::doctor_level;
    for (level, wire) in [
        (Level::Ok, doctor_level::OK),
        (Level::Warn, doctor_level::WARN),
        (Level::Fail, doctor_level::FAIL),
    ] {
        assert_eq!(serde_json::to_value(level).unwrap(), wire);
    }
}

#[test]
fn every_check_that_is_not_ok_names_a_fix() {
    let checks = [
        bwrap_check(&Probe::Missing, &UsernsSysctls::default()),
        bwrap_check(
            &ran(false, "bwrap: setting up uid map: Permission denied"),
            &apparmor(),
        ),
        bwrap_check(
            &Probe::Error("process timed out".into()),
            &UsernsSysctls::default(),
        ),
        userns_check(&apparmor(), false),
        pasta_check(&Probe::Missing),
        tun_check(Err(std::io::ErrorKind::NotFound)),
        tun_check(Err(std::io::ErrorKind::PermissionDenied)),
        tmux_check(&ran(true, "tmux 3.4")),
        tmux_check(&ran(true, "tmux master")),
        systemd_check(false, false, &Probe::Missing),
        systemd_check(false, true, &ran(false, "offline")),
        linger_check(false, Some(false)),
        bind_check(false, "0.0.0.0:7717"),
        web_url_check(Some("http://192.0.2.7:7717/"), None, false),
        web_url_check(None, None, false),
        executable_check("coder", "claude", Err("claude".into())),
        executable_check("coder", "", Err(String::new())),
    ];
    for check in checks {
        assert_ne!(check.level, Level::Ok, "{check:?}");
        assert!(!check.fix.is_empty(), "{check:?}");
    }
}

#[test]
fn a_failed_sandbox_start_points_at_the_sysctl_that_blocks_it() {
    let check = bwrap_check(
        &ran(false, "bwrap: setting up uid map: Permission denied"),
        &apparmor(),
    );
    assert_eq!(check.level, Level::Fail);
    assert!(check.summary.contains("Permission denied"));
    assert!(
        check
            .fix
            .contains("kernel.apparmor_restrict_unprivileged_userns=0")
    );

    let disabled = UsernsSysctls {
        max_user_namespaces: Some(0),
        ..UsernsSysctls::default()
    };
    let check = bwrap_check(&ran(false, ""), &disabled);
    assert!(check.summary.ends_with("no output"));
    assert!(check.fix.contains("user.max_user_namespaces"));

    let debian = UsernsSysctls {
        unprivileged_clone: Some(0),
        ..UsernsSysctls::default()
    };
    assert!(
        userns_check(&debian, false)
            .fix
            .contains("kernel.unprivileged_userns_clone=1")
    );
}

#[test]
fn apparmor_restriction_passes_when_bwrap_still_starts() {
    assert_eq!(userns_check(&apparmor(), true).level, Level::Ok);
    assert_eq!(userns_check(&apparmor(), false).level, Level::Fail);
    assert_eq!(
        userns_check(&UsernsSysctls::default(), false).level,
        Level::Ok,
        "absent switches restrict nothing"
    );
    assert_eq!(
        bwrap_check(&ran(true, ""), &UsernsSysctls::default()).level,
        Level::Ok
    );
}

#[test]
fn tmux_versions_parse_with_suffixes_and_hold_the_floor() {
    assert_eq!(tmux_version("tmux 3.7"), Some((3, 7)));
    assert_eq!(tmux_version("tmux 3.6a"), Some((3, 6)));
    assert_eq!(tmux_version("tmux next-3.8"), Some((3, 8)));
    assert_eq!(tmux_version("tmux 10.0"), Some((10, 0)));
    assert_eq!(tmux_version("tmux master"), None);
    assert_eq!(tmux_version(""), None);

    assert_eq!(tmux_check(&ran(true, "tmux 3.7")).level, Level::Ok);
    assert_eq!(tmux_check(&ran(true, "tmux 4.0")).level, Level::Ok);
    assert_eq!(tmux_check(&ran(true, "tmux 3.6a")).level, Level::Fail);
    assert_eq!(tmux_check(&ran(true, "tmux master")).level, Level::Warn);
    assert_eq!(tmux_check(&Probe::Missing).level, Level::Fail);
}

#[test]
fn host_service_checks_do_not_apply_to_the_sidecar() {
    assert_eq!(systemd_check(true, false, &Probe::Missing).level, Level::Ok);
    assert_eq!(linger_check(true, Some(false)).level, Level::Ok);
    assert_eq!(bind_check(true, "0.0.0.0:7718").level, Level::Ok);
}

#[test]
fn systemd_and_linger_warn_rather_than_fail() {
    assert_eq!(
        systemd_check(false, true, &ran(true, "running")).level,
        Level::Ok
    );
    // is-system-running exits non-zero for degraded; the state still counts.
    let degraded = systemd_check(false, true, &ran(false, "degraded"));
    assert_eq!(degraded.level, Level::Warn);
    assert!(degraded.fix.contains("--failed"));
    assert_eq!(
        systemd_check(false, true, &Probe::Error("process timed out".into())).level,
        Level::Warn
    );
    assert_eq!(linger_check(false, Some(true)).level, Level::Ok);
    let off = linger_check(false, Some(false));
    assert_eq!(off.level, Level::Warn);
    assert!(off.fix.contains("loginctl enable-linger"));
    assert_eq!(linger_check(false, None).level, Level::Warn);
}

#[test]
fn a_network_bind_warns_about_plain_http() {
    assert_eq!(bind_check(false, "127.0.0.1:7717").level, Level::Ok);
    assert_eq!(bind_check(false, "[::1]:7717").level, Level::Ok);
    let lan = bind_check(false, "192.0.2.7:7717");
    assert_eq!(lan.level, Level::Warn);
    assert!(lan.summary.contains("plain HTTP"));
    assert_eq!(bind_check(false, "localhost").level, Level::Warn);
    assert!(bind_is_loopback("127.0.0.1:7717"));
    assert!(!bind_is_loopback("0.0.0.0:7717"));
}

#[test]
fn a_rejected_web_url_fails_without_echoing_it() {
    let secret = "https://user:hunter2@example.org/";
    let check = web_url_check(Some(secret), None, true);
    assert_eq!(check.level, Level::Fail);
    assert!(!check.summary.contains("hunter2"));
    assert!(!check.fix.contains("hunter2"));

    let check = web_url_check(
        Some("https://slopworld.example.org"),
        Some("https://slopworld.example.org/".into()),
        false,
    );
    assert_eq!(check.level, Level::Ok);
    assert!(check.summary.contains("https://slopworld.example.org/"));

    assert_eq!(web_url_check(None, None, true).level, Level::Ok);
    assert_eq!(web_url_check(Some("  "), None, true).level, Level::Ok);
    assert_eq!(web_url_check(None, None, false).level, Level::Warn);
}

#[test]
fn agent_executables_name_the_missing_program_and_the_path_fix() {
    let found = executable_check("coder", "claude --flag", Ok("/usr/bin/claude".into()));
    assert_eq!(found.level, Level::Ok);
    assert!(found.summary.contains("/usr/bin/claude"));

    let missing = executable_check("coder", "claude", Err("claude".into()));
    assert_eq!(missing.id, "agent.coder");
    assert_eq!(missing.level, Level::Fail);
    assert!(missing.summary.contains("claude"));
    assert!(missing.fix.contains("PATH"));

    let empty = executable_check("coder", "", Err(String::new()));
    assert!(empty.summary.contains("command preset is missing"));
}

#[test]
fn resolution_follows_absolute_paths_and_the_daemon_path() {
    assert_eq!(
        resolve_executable("/bin/sh -c true"),
        Ok("/bin/sh".to_string())
    );
    assert_eq!(
        resolve_executable("/nonexistent/slopworld-doctor-agent --x"),
        Err("/nonexistent/slopworld-doctor-agent".to_string())
    );
    assert_eq!(
        resolve_executable("slopworld-doctor-no-such-agent"),
        Err("slopworld-doctor-no-such-agent".to_string())
    );
    assert_eq!(resolve_executable(""), Err(String::new()));
    assert_eq!(resolve_executable("'unterminated"), Err(String::new()));
}

#[test]
fn profile_checks_report_presence_only() {
    let claude = crate::profiles::app("claude").unwrap();
    let ok = profile_check("coder", claude, "default", ProfileState::LoggedIn);
    assert_eq!(ok.id, "profile.coder.claude");
    assert_eq!(ok.level, Level::Ok);
    assert!(ok.fix.is_empty());
    let no_login = profile_check("coder", claude, "work", ProfileState::NoLogin);
    assert_eq!(no_login.level, Level::Warn);
    assert!(no_login.fix.contains("log in"));
    let missing = profile_check("coder", claude, "work", ProfileState::Missing);
    assert_eq!(missing.level, Level::Warn);
    assert!(missing.fix.contains("App profiles"));
}

#[test]
fn probe_output_keeps_one_short_line() {
    assert_eq!(
        first_line(b"\n  tmux 3.7  \nmore\n"),
        Some("tmux 3.7".into())
    );
    assert_eq!(first_line(b" \n"), None);
    assert_eq!(
        first_line("x".repeat(500).as_bytes()).map(|line| line.len()),
        Some(OUTPUT_LIMIT)
    );
}

#[tokio::test]
async fn probes_report_missing_programs_and_exit_status() {
    assert_eq!(
        probe("slopworld-doctor-no-such-tool", &[]).await,
        Probe::Missing
    );
    assert_eq!(
        probe("sh", &["-c", "echo first; echo second; exit 3"]).await,
        ran(false, "first")
    );
    assert_eq!(probe("sh", &["-c", "echo why >&2"]).await, ran(true, "why"));
}

#[test]
fn an_empty_catalog_is_one_ok_line() {
    let checks = agent_checks(&Config::default(), &[], &Table::builtins());
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0].level, Level::Ok);
}
