use super::*;

#[test]
fn directory_write_faults_leave_siblings_readable_and_release_on_drop() {
    let root = std::env::temp_dir().join(format!("slopd-write-fault-{}", uuid::Uuid::new_v4()));
    let agents = root.join("agents");
    std::fs::create_dir_all(&agents).unwrap();
    let record = agents.join("worker.toml");
    std::fs::write(&record, "original").unwrap();
    let fault = fail_writes(&agents);
    assert!(check_write_fault(&agents).is_err());
    assert!(check_write_fault(&record).is_err());
    check_write_fault(&root.join("agents-other/worker.toml")).unwrap();
    assert_eq!(std::fs::read_to_string(&record).unwrap(), "original");
    drop(fault);
    check_write_fault(&record).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn stores_follow_their_independent_application_roots() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    for (key, child) in [
        ("SLOPD_CONFIG_ROOT", "config"),
        ("SLOPD_DATA", "data"),
        ("SLOPD_CACHE", "cache"),
    ] {
        crate::test_support::set_env(key, root.join(child));
    }
    assert_eq!(config_root(), root.join("config"));
    assert_eq!(config_file(), root.join("config/config.toml"));
    assert_eq!(data_root(), root.join("data"));
    assert_eq!(cache_root(), root.join("cache"));
    assert_eq!(crate::sandbox::state_root(), root.join("data/sessions"));
    for child in ["config", "data"] {
        assert!(crate::sandbox::refused(root.join(child).to_str().unwrap()).is_some());
    }
}

/// SW-360: a test that forgets isolated() must never reach the developer's live daemon
/// state. Its roots are absent (a fresh install to read) and refuse every write.
#[test]
fn tests_outside_isolated_never_resolve_real_roots() {
    let not_isolated = std::path::Path::new(crate::test_support::NOT_ISOLATED_ROOT);
    let roots = [
        config_root(),
        config_file(),
        data_root(),
        cache_root(),
        crate::endpoint::path(),
        crate::activity::cache_path(),
        crate::sandbox::state_root(),
    ];
    for path in &roots {
        assert!(path.starts_with(not_isolated), "{}", path.display());
        assert!(!path.exists(), "{}", path.display());
    }
    assert!(std::fs::create_dir_all(data_root().join("sessions")).is_err());
    assert!(std::fs::write(config_file(), "token").is_err());
    // Protected-path checks still work: an absent root resolves like any missing path.
    assert!(crate::sandbox::refused(config_root().to_str().unwrap()).is_some());
    assert!(crate::sandbox::refused("/usr").is_none());
}

/// isolated() redirects every root, configuration included, without per-test overrides.
#[test]
fn isolated_tests_get_every_root_under_their_temporary_directory() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    assert_eq!(config_root(), root.join("config"));
    assert_eq!(data_root(), root.join("data"));
    assert_eq!(cache_root(), root.join("cache"));
    assert_eq!(
        crate::endpoint::path(),
        root.join("config/endpoints/local.toml")
    );
}

#[test]
fn normalized_bindings_follow_aliases_and_keep_missing_suffixes() {
    let root = std::env::temp_dir().join(format!("slopd-binding-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(root.join("real")).unwrap();
    std::os::unix::fs::symlink(root.join("real"), root.join("alias")).unwrap();
    assert_eq!(
        normalize(&root.join("alias/missing/record.toml")).unwrap(),
        root.join("real/missing/record.toml")
    );
    std::os::unix::fs::symlink(root.join("absent"), root.join("dangling")).unwrap();
    normalize(&root.join("dangling/record.toml")).unwrap_err();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn sorted_directory_reads_preserve_order_and_caller_error_policy() {
    let root = std::env::temp_dir().join(format!("slopd-scan-{}", uuid::Uuid::new_v4()));
    assert!(read_sorted_dir(&root, Err).unwrap().is_empty());
    std::fs::create_dir(&root).unwrap();
    for name in ["z.toml", "a.TOML", "m.txt"] {
        std::fs::write(root.join(name), "").unwrap();
    }
    assert_eq!(
        read_sorted_dir(&root, Err).unwrap(),
        ["a.TOML", "m.txt", "z.toml"].map(|name| root.join(name))
    );
    let blocked = root.join("z.toml");
    read_sorted_dir(&blocked, Err).unwrap_err();
    let mut failures = 0;
    assert!(
        read_sorted_dir(&blocked, |_| {
            failures += 1;
            Ok(())
        })
        .unwrap()
        .is_empty()
    );
    assert_eq!(failures, 1);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn dir_stamp_returns_none_for_a_missing_directory() {
    let path = std::env::temp_dir().join(format!("slopworld-missing-dir-{}", std::process::id()));
    assert_eq!(dir_stamp(&path), None);
}

#[test]
fn private_toml_is_written_with_owner_only_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let root = std::env::temp_dir().join(format!(
        "slopworld-private-toml-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let path = root.join("nested/cache.toml");

    write_atomic(&path, "secret = true\n").unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "secret = true\n");
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn atomic_replacement_cleans_a_temporary_file_when_install_fails() {
    let root = std::env::temp_dir().join(format!(
        "slopworld-atomic-failure-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let target = root.join("target.toml");
    std::fs::create_dir(&target).unwrap();

    assert!(write_atomic(&target, "new").is_err());
    let leftovers: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .collect();
    assert_eq!(leftovers, vec![target]);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn atomic_replacement_preserves_a_preexisting_temporary_file() {
    let root = crate::test_support::fixture("temp-owner");
    let target = root.join("target.toml");
    let temp = target.with_extension("toml.tmp");
    std::fs::write(&temp, "someone else's data").unwrap();
    write_atomic(&target, "secret").unwrap();
    assert_eq!(
        std::fs::read_to_string(&temp).unwrap(),
        "someone else's data"
    );
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "secret");
}

#[tokio::test]
async fn async_atomic_replacement_keeps_private_store_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let root = std::env::temp_dir().join(format!(
        "slopworld-atomic-async-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    let path = root.join("nested/config.toml");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "old contents").unwrap();
    write_atomic_async(&path, "secret = true\n").await.unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "secret = true\n");
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn async_replacement_ignores_leftovers_and_publishes_complete_contents() {
    let root = crate::test_support::fixture("leftovers");
    let target = root.join("config.toml");
    let leftover = temp_path(&target);
    std::fs::write(&leftover, "interrupted save").unwrap();
    let text = "complete contents".repeat(200_000);
    write_atomic_async(&target, &text).await.unwrap();
    assert_eq!(std::fs::read_to_string(&target).unwrap(), text);
    assert_eq!(
        std::fs::read_to_string(&leftover).unwrap(),
        "interrupted save"
    );
}

#[test]
fn missing_parents_of_atomic_writes_are_created_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    write_atomic(&dir.path().join("config/nested/a.toml"), "a").unwrap();
    assert_eq!(mode(&dir.path().join("config")), 0o700);
    assert_eq!(mode(&dir.path().join("config/nested")), 0o700);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime
        .block_on(write_atomic_async(&dir.path().join("data/b.toml"), "b"))
        .unwrap();
    assert_eq!(mode(&dir.path().join("data")), 0o700);
    // An existing directory keeps the mode its owner chose.
    std::fs::set_permissions(
        dir.path().join("data"),
        std::fs::Permissions::from_mode(0o750),
    )
    .unwrap();
    write_atomic(&dir.path().join("data/c.toml"), "c").unwrap();
    assert_eq!(mode(&dir.path().join("data")), 0o750);
}

#[test]
fn startup_sweeps_only_the_temporary_files_of_unfinished_writes() {
    let root = crate::test_support::fixture("temp-sweep");
    let deep = root.join("sessions/one/home");
    std::fs::create_dir_all(&deep).unwrap();
    let unfinished = |dir: &Path| {
        let path = temp_path(&dir.join("record.toml"));
        std::fs::write(&path, "secret").unwrap();
        path
    };
    let swept = [unfinished(&root), unfinished(&root.join("sessions/one"))];
    let old_peer = root.join(format!(".peer-{}.tmp", uuid::Uuid::new_v4()));
    let old = std::fs::File::create(&old_peer).unwrap();
    old.set_modified(SystemTime::now() - 2 * PEER_TEMP_AGE)
        .unwrap();
    let new_peer = root.join(format!(".peer-{}.tmp", uuid::Uuid::new_v4()));
    let kept = [
        new_peer,
        root.join("record.toml"),
        root.join(".slopworld-notes.tmp"),
        unfinished(&deep),
    ];
    for path in &kept {
        std::fs::write(path, "kept").unwrap();
    }

    sweep_temp_files(&root, 2);
    sweep_temp_files(&root.join("missing"), 2);

    for path in swept.iter().chain([&old_peer]) {
        assert!(!path.exists(), "{}", path.display());
    }
    for path in &kept {
        assert!(path.exists(), "{}", path.display());
    }
}
