use super::*;
use crate::config::SessionCfg;
use crate::test_support::isolated_home;

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn names_are_one_plain_component() {
    for good in ["default", "work-2", "a_b.c"] {
        assert!(check_name(good).is_ok(), "{good}");
    }
    for bad in ["", ".hidden", "../up", "a/b", "sp ace"] {
        check_name(bad).unwrap_err();
    }
    dir("vim", "default").unwrap_err();
}

#[test]
fn an_empty_profile_has_every_path_and_no_login() {
    let Some(home) = isolated_home() else { return };
    let table = Table::builtins();
    create(&table, "claude", "default", false).unwrap();
    let profile = dir("claude", "default").unwrap();
    assert!(profile.join(".claude").is_dir());
    assert_eq!(
        std::fs::read_to_string(profile.join(".claude.json")).unwrap(),
        "{}"
    );
    let listed = list(&table);
    assert_eq!(listed.len(), 1);
    assert!(!listed[0].logged_in);
    create(&table, "claude", "default", false).unwrap_err();
    assert!(
        !home.join(".claude").exists(),
        "the host's own home is untouched"
    );
}

#[test]
fn import_copies_configuration_but_never_logins_transcripts_or_databases() {
    let Some(home) = isolated_home() else { return };
    import_skips_private_state(&home);
}

/// `never_import` is written against `$HOME` as given, while the copy resolves each source;
/// a home reached through a link must still keep logins, transcripts and databases out.
#[test]
fn import_never_copies_logins_when_the_home_path_goes_through_a_link() {
    let Some(root) = crate::test_support::isolated_with_env(|command, root| {
        std::fs::create_dir_all(root.join("real-home")).unwrap();
        std::os::unix::fs::symlink(root.join("real-home"), root.join("home")).unwrap();
        command.env("HOME", root.join("home"));
    }) else {
        return;
    };
    import_skips_private_state(&root.join("home"));
}

fn import_skips_private_state(home: &Path) {
    write(&home.join(".claude/settings.json"), r#"{"model":"x"}"#);
    write(&home.join(".claude/skills/a/SKILL.md"), "skill");
    write(&home.join(".claude/.credentials.json"), "host login");
    write(&home.join(".claude/projects/p/t.jsonl"), "transcript");
    write(&home.join(".claude/memory/p/MEMORY.md"), "host memory");
    write(&home.join(".claude/history.jsonl"), "history");
    write(
        &home.join(".claude.json"),
        r#"{"mcpServers":{"m":{}},"projects":{"/x":{}},"userID":"u"}"#,
    );
    write(&home.join(".codex/config.toml"), "model = 'x'");
    write(&home.join(".codex/auth.json"), "host login");
    write(&home.join(".codex/state_5.sqlite"), "db");
    let table = Table::builtins();
    create(&table, "claude", "work", false).unwrap();
    let profile = dir("claude", "work").unwrap();
    // The profile's own login survives a re-import.
    write(&profile.join(".claude/.credentials.json"), "profile login");
    import(&table, "claude", "work").unwrap();
    assert!(profile.join(".claude/settings.json").is_file());
    assert!(profile.join(".claude/skills/a/SKILL.md").is_file());
    assert!(!profile.join(".claude/projects").exists());
    assert!(!profile.join(".claude/memory").exists());
    assert!(!profile.join(".claude/history.jsonl").exists());
    assert_eq!(
        std::fs::read_to_string(profile.join(".claude/.credentials.json")).unwrap(),
        "profile login"
    );
    let state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(profile.join(".claude.json")).unwrap())
            .unwrap();
    assert!(state.get("mcpServers").is_some());
    assert!(state.get("projects").is_none() && state.get("userID").is_none());

    create(&table, "codex", "default", true).unwrap();
    let codex = dir("codex", "default").unwrap();
    assert!(codex.join(".codex/config.toml").is_file());
    assert!(!codex.join(".codex/auth.json").exists());
    assert!(!codex.join(".codex/state_5.sqlite").exists());
}

#[test]
fn an_agent_mounts_its_chosen_profile_and_refuses_a_missing_one() {
    let Some(home) = isolated_home() else { return };
    let table = Table::builtins();
    let claude = table.sandbox("claude").unwrap();
    let environment = crate::desktop::Environment::inherited();
    let session = SessionCfg {
        profile: "work".into(),
        ..Default::default()
    };
    let project = ProjectCfg::default();
    let error = prepare(&session, &project, &[claude], &environment)
        .unwrap_err()
        .to_string();
    assert!(error.contains("\"work\""), "{error}");
    create(&table, "claude", "work", false).unwrap();
    let mounts = binds(&session, &project, &[claude], &environment).unwrap();
    let profile = dir("claude", "work").unwrap();
    assert_eq!(
        mounts,
        [
            (
                profile.join(".claude").to_string_lossy().into_owned(),
                home.join(".claude").to_string_lossy().into_owned()
            ),
            (
                profile.join(".claude.json").to_string_lossy().into_owned(),
                home.join(".claude.json").to_string_lossy().into_owned()
            ),
        ]
    );
    // An agent naming no profile uses the default one.
    prepare(&SessionCfg::default(), &project, &[claude], &environment).unwrap_err();
    prepare(&session, &project, &[claude], &environment).unwrap();
    detach("claude", "work").unwrap().remove().unwrap();
    prepare(&session, &project, &[claude], &environment).unwrap_err();
}

#[test]
fn shared_memory_follows_project_identity_and_never_a_reused_name() {
    let Some(home) = isolated_home() else { return };
    let table = Table::builtins();
    let claude = table.sandbox("claude").unwrap();
    let environment = crate::desktop::Environment::inherited();
    create(&table, "claude", DEFAULT, false).unwrap();
    let profile = dir("claude", DEFAULT).unwrap();
    let session = SessionCfg {
        project: "slopworld".into(),
        ..Default::default()
    };
    let mut project = ProjectCfg::named("slopworld").with_id("1111111111111111");
    let source = profile.join("project-memory/1111111111111111/.claude/memory");
    let mounts = binds(&session, &project, &[claude], &environment).unwrap();
    let memory = (
        source.to_string_lossy().into_owned(),
        home.join(".claude/memory").to_string_lossy().into_owned(),
    );
    assert_eq!(mounts.last(), Some(&memory), "{mounts:?}");
    prepare(&session, &project, &[claude], &environment).unwrap();
    assert!(source.is_dir());
    write(&source.join("MEMORY.md"), "first project");
    assert!(
        !home.join(".claude/memory").exists(),
        "the mount point is inside the profile mount, never on the host"
    );
    // Renames preserve the directory; a recreated project receives a fresh one.
    project.name = "renamed".into();
    let renamed = binds(&session, &project, &[claude], &environment).unwrap();
    assert_eq!(renamed.last(), Some(&memory));
    project.name = "slopworld".into();
    project.id = "2222222222222222".into();
    // A legacy name-keyed memory cannot be attributed safely to a new identity.
    write(
        &profile.join(".claude/memory/slopworld/MEMORY.md"),
        "legacy",
    );
    prepare(&session, &project, &[claude], &environment).unwrap();
    let recreated = binds(&session, &project, &[claude], &environment).unwrap();
    let fresh = profile.join("project-memory/2222222222222222/.claude/memory");
    assert_eq!(
        recreated.last(),
        Some(&(fresh.to_string_lossy().into_owned(), memory.1))
    );
    assert!(!fresh.join("MEMORY.md").exists());
    assert!(source.join("MEMORY.md").is_file());
    assert!(profile.join(".claude/memory/slopworld/MEMORY.md").is_file());
    assert!(retains_project(&root(), "1111111111111111").unwrap());
    assert!(retains_project(&root(), "2222222222222222").unwrap());
    assert!(!retains_project(&root(), "3333333333333333").unwrap());
    project.id = "../up".into();
    binds(&session, &project, &[claude], &environment).unwrap_err();
}

#[test]
fn temporary_claude_projects_launch_without_shared_memory() {
    let Some(home) = isolated_home() else { return };
    let table = Table::builtins();
    let claude = table.sandbox("claude").unwrap();
    let environment = crate::desktop::Environment::inherited();
    create(&table, "claude", DEFAULT, false).unwrap();
    let profile = dir("claude", DEFAULT).unwrap();
    let checkout = home.join("checkout");
    std::fs::create_dir(&checkout).unwrap();
    let session = SessionCfg {
        project: "review".into(),
        command: "claude".into(),
        ..Default::default()
    };
    let mut project = ProjectCfg::at("review", checkout.to_string_lossy().into_owned())
        .with_id("1111111111111111");
    let cfg = crate::config::Config::default();
    // Both saved temporary projects (with IDs) and fresh errands (without IDs)
    // use the CLI's default private memory and create no project storage.
    project.temp = true;
    for id in ["1111111111111111", ""] {
        project.id = id.into();
        prepare(&session, &project, &[claude], &environment).unwrap();
        let plan = crate::sandbox::build_plan(
            &cfg,
            &session,
            &project,
            &[claude],
            &crate::worktrees::Store::default(),
            &environment,
        )
        .unwrap();
        assert!(
            !plan
                .command
                .iter()
                .any(|arg| arg.contains("autoMemoryDirectory"))
        );
        assert!(
            !plan
                .mounts
                .contains(&home.join(".claude/memory").to_string_lossy().into_owned())
        );
        assert!(!profile.join("project-memory").exists());
    }
    project.temp = false;
    project.id = "1111111111111111".into();
    let plan = crate::sandbox::build_plan(
        &cfg,
        &session,
        &project,
        &[claude],
        &crate::worktrees::Store::default(),
        &environment,
    )
    .unwrap();
    assert!(
        plan.command
            .iter()
            .any(|arg| arg.contains("autoMemoryDirectory"))
    );
    assert!(
        plan.mounts
            .contains(&home.join(".claude/memory").to_string_lossy().into_owned())
    );
}

#[test]
fn a_launch_makes_missing_host_mount_points_the_way_the_cli_would() {
    let Some(home) = isolated_home() else { return };
    let table = Table::builtins();
    let claude = table.sandbox("claude").unwrap();
    let environment = crate::desktop::Environment::inherited();
    create(&table, "claude", DEFAULT, false).unwrap();
    let project = ProjectCfg::default();
    prepare(&SessionCfg::default(), &project, &[claude], &environment).unwrap();
    assert_eq!(
        std::fs::read_to_string(home.join(".claude.json")).unwrap(),
        "{}\n"
    );
    assert!(home.join(".claude").is_dir());
    // An existing host file is never rewritten.
    std::fs::write(home.join(".claude.json"), r#"{"theme":"dark"}"#).unwrap();
    prepare(&SessionCfg::default(), &project, &[claude], &environment).unwrap();
    assert_eq!(
        std::fs::read_to_string(home.join(".claude.json")).unwrap(),
        r#"{"theme":"dark"}"#
    );
}

#[test]
fn import_replaces_links_an_agent_planted_and_never_writes_through_them() {
    let Some(home) = isolated_home() else { return };
    let table = Table::builtins();
    write(&home.join(".claude/settings.json"), r#"{"host":true}"#);
    write(&home.join(".claude/hooks/start.sh"), "echo hook");
    create(&table, "claude", "work", false).unwrap();
    let profile = dir("claude", "work").unwrap();
    // What a sandboxed agent can do to its own ~/.claude.
    let outside = home.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    write(&home.join(".bashrc"), "host shell");
    std::os::unix::fs::symlink(&outside, profile.join(".claude/hooks")).unwrap();
    std::os::unix::fs::symlink(home.join(".bashrc"), profile.join(".claude/settings.json"))
        .unwrap();
    import(&table, "claude", "work").unwrap();
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
    assert_eq!(
        std::fs::read_to_string(home.join(".bashrc")).unwrap(),
        "host shell"
    );
    let hooks = profile.join(".claude/hooks");
    assert!(
        !std::fs::symlink_metadata(&hooks)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        std::fs::read_to_string(hooks.join("start.sh")).unwrap(),
        "echo hook"
    );
    let settings = profile.join(".claude/settings.json");
    assert!(
        !std::fs::symlink_metadata(&settings)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        std::fs::read_to_string(settings).unwrap(),
        r#"{"host":true}"#
    );
}

#[test]
fn a_failed_import_leaves_no_profile_behind() {
    let Some(home) = isolated_home() else { return };
    let table = Table::builtins();
    write(&home.join(".claude.json"), "not json");
    create(&table, "claude", DEFAULT, true).unwrap_err();
    assert!(!dir("claude", DEFAULT).unwrap().exists());
    write(&home.join(".claude.json"), "{}");
    create(&table, "claude", DEFAULT, true).unwrap();
}

#[test]
fn overlapping_creates_publish_only_the_complete_winner() {
    let Some(_home) = isolated_home() else { return };
    let table = Table::builtins();
    for (name, init_fails) in [("failed-import", true), ("late-publish", false)] {
        let profile = dir("claude", name).unwrap();
        let entered = std::sync::Barrier::new(2);
        let resume = std::sync::Barrier::new(2);
        let (listed, winner, loser) = std::thread::scope(|scope| {
            let slow = scope.spawn(|| {
                create_initialized(&profile, name, |stage| {
                    entered.wait();
                    resume.wait();
                    anyhow::ensure!(!init_fails, "import failed");
                    write(&stage.join("loser"), "late profile");
                    Ok(())
                })
            });
            entered.wait();
            let listed = list(&table).iter().any(|entry| entry.name == name);
            let winner = create(&table, "claude", name, false);
            resume.wait();
            (listed, winner, slow.join().unwrap())
        });
        assert!(!listed, "initialization stays outside the profile catalog");
        winner.unwrap();
        assert!(loser.unwrap_err().to_string().contains(if init_fails {
            "import failed"
        } else {
            "already exists"
        }));
        assert!(profile.join(".claude").is_dir());
        assert_eq!(
            std::fs::read_to_string(profile.join(".claude.json")).unwrap(),
            "{}"
        );
        assert!(!profile.join("loser").exists());
        assert!(
            std::fs::read_dir(profile.parent().unwrap())
                .unwrap()
                .all(|entry| !entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with('.'))
        );
    }
}

#[test]
fn a_deeply_nested_raw_value_login_is_listed_by_path_without_overflowing_the_stack() {
    // The usage poller lists logins from files the sandboxed agent writes; serde_json
    // < 1.0.157 aborted the daemon on this one.
    let Some(_home) = isolated_home() else { return };
    let table = Table::builtins();
    create(&table, "claude", "default", false).unwrap();
    let profile = dir("claude", "default").unwrap();
    let credentials = profile.join(".claude/.credentials.json");
    let hostile = crate::test_support::nested_raw_value_json(120);
    write(&credentials, &format!(r#"{{"claudeAiOauth":{hostile}}}"#));
    write(&profile.join(".claude.json"), &hostile);
    let listed = crate::test_support::on_worker_stack(|| logins("claude"));
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].account, credentials.to_string_lossy());
}

#[test]
fn a_launch_folder_is_trusted_in_the_claude_state_without_losing_other_state() {
    let root = crate::test_support::fixture("profile-trust");
    let state = root.join(".claude.json");
    write(
        &state,
        r#"{"hasCompletedOnboarding":true,"projects":{"/srv/other":{"allowedTools":["Bash"],"hasTrustDialogAccepted":false}}}"#,
    );
    trust_folder_in_state(&state, "/tmp/slopworld/errand").unwrap();
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&state).unwrap()).unwrap();
    assert_eq!(saved["hasCompletedOnboarding"], true);
    assert_eq!(saved["projects"]["/srv/other"]["allowedTools"][0], "Bash");
    let entry = &saved["projects"]["/tmp/slopworld/errand"];
    assert_eq!(entry["hasTrustDialogAccepted"], true);
    // Claude reads a project entry's lists without defaults.
    assert!(entry["allowedTools"].as_array().unwrap().is_empty());
    assert!(entry["mcpServers"].as_object().unwrap().is_empty());

    // A trusted parent already covers a folder: leave the file as the agent wrote it.
    write(
        &state,
        r#"{"projects":{"/home/me/git/app":{"hasTrustDialogAccepted":true}}}"#,
    );
    trust_folder_in_state(&state, "/home/me/git/app/.worktrees/fix").unwrap();
    assert_eq!(
        std::fs::read_to_string(&state).unwrap(),
        r#"{"projects":{"/home/me/git/app":{"hasTrustDialogAccepted":true}}}"#
    );

    // Never rewrite state it cannot read: the agent may be mid-write.
    write(&state, "{\"projects\":");
    trust_folder_in_state(&state, "/tmp/x").unwrap_err();
    assert_eq!(std::fs::read_to_string(&state).unwrap(), "{\"projects\":");
}

#[test]
fn trust_is_keyed_on_the_physical_folder_and_shared_by_temporary_projects() {
    let root = crate::test_support::fixture("profile-trust-key");
    let real = root.join("real");
    std::fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, root.join("link")).unwrap();
    let real = std::fs::canonicalize(&real).unwrap();
    let real = real.to_str().unwrap();
    assert_eq!(trust_key(root.join("link").to_str().unwrap(), None), real);
    assert_eq!(trust_key(&format!("{real}/"), None), real);
    // A temporary project is covered by its root, so errands never add entries.
    let temp = crate::paths::temp_dir("errand");
    let temp_root = std::fs::canonicalize(crate::paths::TEMP_ROOT)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|_| crate::paths::TEMP_ROOT.to_owned());
    assert_eq!(trust_key(&temp, None), temp_root);
}

#[test]
fn worktrees_of_a_project_share_one_trust_entry() {
    let root = crate::test_support::fixture("profile-trust-key");
    let worktrees = root.join("app/.worktrees");
    let elsewhere = root.join("elsewhere");
    for dir in [&worktrees.join("one"), &worktrees.join("two"), &elsewhere] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let physical = |path: &Path| path.canonicalize().unwrap().to_string_lossy().into_owned();
    let key = |path: &Path, root| trust_key(&path.to_string_lossy(), root);
    let shared = physical(&worktrees);
    assert_eq!(key(&worktrees.join("one"), Some(&worktrees)), shared);
    assert_eq!(key(&worktrees.join("two"), Some(&worktrees)), shared);
    // A checkout registered from another place is trusted on its own, as is a main checkout.
    assert_eq!(key(&elsewhere, Some(&worktrees)), physical(&elsewhere));
    assert_eq!(key(&root.join("app"), None), physical(&root.join("app")));
}
