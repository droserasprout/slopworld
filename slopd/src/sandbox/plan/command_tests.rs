use super::*;
use crate::sandbox::plan::LaunchSecrets;

fn plan(command: &str, environment: &[&str], descriptor: Option<&[&str]>) -> LaunchPlan {
    let strings = |args: &[&str]| args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>();
    LaunchPlan {
        secrets: descriptor.map(|args| LaunchSecrets {
            prompt: None,
            path: "/nonexistent/launch-args".into(),
            args: strings(args),
        }),
        session: "a".into(),
        limits: Vec::new(),
        pasta: Vec::new(),
        bwrap: Vec::new(),
        cwd: "/".into(),
        environment: strings(environment),
        mounts: Vec::new(),
        command: vec![command.to_owned(), "--flag".to_owned()],
        known_secrets: Vec::new(),
    }
}

fn bin_with(name: &str) -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(name);
    std::fs::write(&path, "#!/bin/sh\n").expect("write executable");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    dir
}

#[test]
fn relative_path_entries_resolve_in_the_checkout_and_defer_when_unmapped() {
    use crate::config::{Config, ProjectCfg, SessionCfg};
    use crate::desktop::Environment;
    use crate::presets::SandboxPreset;

    let checkout = bin_with("root-agent");
    let bin = checkout.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    std::fs::hard_link(checkout.path().join("root-agent"), bin.join("bin-agent")).unwrap();
    let project = ProjectCfg::at("repo", checkout.path().to_str().unwrap());
    let plan_for = |executable: &str, path: &str| {
        let session = SessionCfg {
            cmd: Some(executable.into()),
            ..SessionCfg::named("agent").in_project("repo")
        };
        let preset = SandboxPreset {
            setenv: [("PATH".to_owned(), path.to_owned())].into(),
            ..Default::default()
        };
        crate::sandbox::build_plan(
            &Config::default(),
            &session,
            &project,
            &[&preset],
            &crate::worktrees::Store::default(),
            &Environment::inherited(),
        )
        .unwrap()
    };
    plan_for("bin-agent", "bin").check_command().unwrap();
    plan_for("root-agent", "/nonexistent:")
        .check_command()
        .unwrap();
    let mut missing = plan_for("missing-agent", "bin");
    assert!(missing.check_command().is_err());
    // A private directory over the candidate cannot be checked on the host.
    let guest_bin = format!("{}/bin", missing.cwd);
    missing.mounts.extend(["--tmpfs".into(), guest_bin]);
    missing.check_command().unwrap();
}

#[test]
fn the_descriptor_path_overrides_the_plain_environment() {
    let plan = plan(
        "agent",
        &["--setenv", "PATH", "/plain", "--args", "3"],
        Some(&[
            "--setenv",
            "PATH",
            "/inherited",
            "--setenv",
            "PATH",
            "/preset",
        ]),
    );
    assert_eq!(plan.search_path(), "/preset");
}

#[test]
fn a_launch_without_path_searches_the_execvp_default() {
    assert_eq!(plan("agent", &[], None).search_path(), DEFAULT_SEARCH_PATH);
}

#[test]
fn a_command_on_the_launch_path_starts() {
    let bin = bin_with("agent");
    let search = format!("/nonexistent:{}", bin.path().display());
    let plan = plan("agent", &[], Some(&["--setenv", "PATH", &search]));
    plan.check_command().expect("agent is on PATH");
}

#[test]
fn a_missing_command_names_itself_the_path_and_the_guide() {
    let plan = plan(
        "missing-agent-cli",
        &[],
        Some(&["--setenv", "PATH", "/nonexistent/one:/nonexistent/two"]),
    );
    let error = plan
        .check_command()
        .expect_err("missing command")
        .to_string();
    assert!(error.contains("missing-agent-cli"), "{error}");
    assert!(
        error.contains("/nonexistent/one:/nonexistent/two"),
        "{error}"
    );
    assert!(error.contains(MISSING_COMMAND_GUIDE), "{error}");
    assert!(
        !error.contains("--flag"),
        "arguments stay out of the error: {error}"
    );
}

#[test]
fn a_non_executable_file_does_not_count() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("agent"), "data").expect("write file");
    let search = dir.path().display().to_string();
    let plan = plan("agent", &[], Some(&["--setenv", "PATH", &search]));
    assert!(plan.check_command().is_err());
}

#[test]
fn absolute_commands_are_checked_in_place() {
    let bin = bin_with("agent");
    let present = bin.path().join("agent").display().to_string();
    plan(&present, &[], None)
        .check_command()
        .expect("absolute command exists");
    let error = plan("/nonexistent/agent", &[], None)
        .check_command()
        .expect_err("absolute command is missing")
        .to_string();
    assert!(error.contains("/nonexistent/agent"), "{error}");
    assert!(error.contains(MISSING_COMMAND_GUIDE), "{error}");
}

#[test]
fn relative_paths_are_left_to_the_launch_directory() {
    plan("./bin/agent", &[], None)
        .check_command()
        .expect("not judged here");
}
