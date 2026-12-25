use super::*;
use std::fs;
use std::time::{Duration, SystemTime};

// These tests run both deletion stages back to back.
fn delete_stored_state(kind: &str, key: &str, sessions: &[SessionCfg]) -> Result<()> {
    detach_stored_state(kind, key, sessions)?.remove().map(drop)
}

fn empty_trash() -> Result<usize> {
    detach_trash()?.remove()
}

fn purge_trash() -> Result<usize> {
    detach_expired_trash()?.remove()
}

fn session(name: &str) -> SessionCfg {
    SessionCfg::named(name).with_state_id(crate::storage_id::draft_identity())
}

fn seed(s: &SessionCfg) -> PathBuf {
    let path = state_dir(s).unwrap();
    fs::create_dir_all(path.join("home")).unwrap();
    fs::write(path.join("home/memory"), "remember me").unwrap();
    fs::create_dir_all(persistent_tmp_path(s).unwrap()).unwrap();
    fs::write(path.join("tmp/work"), "unfinished work").unwrap();
    path
}

fn key(path: &Path) -> &str {
    path.file_name().unwrap().to_str().unwrap()
}

fn age(path: &Path, days: u64) {
    fs::File::open(path)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60))
        .unwrap();
}

#[test]
fn trash_restore_uses_identity_after_rename_and_can_roll_back() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let mut s = session("original");
    let live = seed(&s);
    let trash = trash_state(&s, "reset / unsafe").unwrap().unwrap();
    assert!(!live.exists());
    assert!(key(&trash).contains("-reset---unsafe-"));
    assert_eq!(trashed_session(key(&trash)).unwrap().name, "original");
    assert_eq!(
        fs::read(trash.join("tmp/work")).unwrap(),
        b"unfinished work"
    );
    s.name = "renamed".into();
    assert_eq!(
        restore_stored_state(key(&trash), &[s.clone()]).unwrap(),
        "renamed"
    );
    assert!(!trash.exists());
    assert_eq!(fs::read(live.join("home/memory")).unwrap(), b"remember me");
    rollback_restored_state(key(&trash), &s).unwrap();
    assert!(!live.exists());
    assert!(trash.join(TRASH_SESSION).is_file());
    restore_trashed_state(&s, &trash).unwrap();
    assert_eq!(fs::read(live.join("tmp/work")).unwrap(), b"unfinished work");
    assert!(!live.join(TRASH_SESSION).exists());
    finish_restored_state(&s).unwrap();
    restore_trashed_state(&s, &trash).unwrap();
}

#[test]
fn restore_deleted_agent_retains_archived_identity_and_rejects_fresh_state() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let s = session("deleted");
    let live = seed(&s);
    let trash = trash_state(&s, "delete").unwrap().unwrap();
    seed(&s);
    fs::write(live.join("home/memory"), "new state").unwrap();
    assert!(
        restore_stored_state(key(&trash), &[])
            .unwrap_err()
            .to_string()
            .contains("fresh state")
    );
    assert_eq!(fs::read(live.join("home/memory")).unwrap(), b"new state");
    assert_eq!(fs::read(trash.join("home/memory")).unwrap(), b"remember me");
    remove_ephemeral_state(&s).unwrap();
    assert_eq!(restore_stored_state(key(&trash), &[]).unwrap(), "deleted");
    finish_restored_state(&s).unwrap();
    assert_eq!(fs::read(live.join("home/memory")).unwrap(), b"remember me");
}

#[test]
fn restore_rejects_missing_corrupt_and_unsafe_metadata_without_moving_data() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    assert!(
        restore_stored_state("missing", &[])
            .unwrap_err()
            .to_string()
            .contains("no such")
    );
    let trash = trash_root().join("broken");
    fs::create_dir_all(&trash).unwrap();
    fs::write(trash.join("payload"), "keep").unwrap();
    restore_stored_state("broken", &[]).unwrap_err();
    fs::write(trash.join(TRASH_SESSION), "invalid [toml").unwrap();
    restore_stored_state("broken", &[]).unwrap_err();
    for identity in ["../escape", ".trash", "not-a-uuid"] {
        let mut s = session("broken");
        s.state_id = identity.into();
        fs::write(trash.join(TRASH_SESSION), toml::to_string(&s).unwrap()).unwrap();
        assert!(
            restore_stored_state("broken", &[])
                .unwrap_err()
                .to_string()
                .contains("invalid private-state identity")
        );
        assert_eq!(fs::read(trash.join("payload")).unwrap(), b"keep");
    }
}

#[test]
fn failed_trash_metadata_write_restores_the_original_tree() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let s = session("rollback");
    let live = seed(&s);
    fs::create_dir(live.join(TRASH_SESSION)).unwrap();
    trash_state(&s, "reset").unwrap_err();
    assert_eq!(fs::read(live.join("home/memory")).unwrap(), b"remember me");
    assert_eq!(fs::read_dir(trash_root()).unwrap().count(), 0);
}

fn measured(entries: Vec<StoredState>) -> Vec<StoredState> {
    entries.into_iter().map(measure_stored_entry).collect()
}

#[test]
fn quick_inventory_keeps_paths_and_ownership_without_tree_sizes() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let active = session("active");
    seed(&active);
    let orphan = session("orphan");
    seed(&orphan);
    let deleted = session("deleted");
    seed(&deleted);
    let expired = trash_state(&deleted, "delete").unwrap().unwrap();
    age(&expired, 15);
    let quick = stored_states(&[active]);
    let measured = measured(quick.clone());
    assert!(expired.exists(), "inventory must not purge expired trash");
    assert_eq!(quick.len(), 3);
    assert_eq!(quick.len(), measured.len());
    for (quick, measured) in quick.iter().zip(&measured) {
        assert_eq!(quick.kind, measured.kind);
        assert_eq!(quick.key, measured.key);
        assert_eq!(quick.path, measured.path);
        assert_eq!(quick.session, measured.session);
        assert_eq!(quick.modified, measured.modified);
        assert_eq!(quick.bytes, 0);
        assert!(measured.bytes > 0);
    }
}

#[test]
fn inventory_distinguishes_owners_orphans_and_archived_sessions() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    assert!(stored_states(&[]).is_empty());
    let active = session("active");
    seed(&active);
    let orphan = session("orphan");
    seed(&orphan);
    let deleted = session("deleted");
    seed(&deleted);
    let deleted_trash = trash_state(&deleted, "delete").unwrap().unwrap();
    let mut renamed = session("before");
    seed(&renamed);
    let renamed_trash = trash_state(&renamed, "reset").unwrap().unwrap();
    renamed.name = "after".into();
    let entries = measured(stored_states(&[active.clone(), renamed]));
    assert_eq!(entries.len(), 4);
    assert_eq!(
        entries.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(),
        ["active", "orphan", "trash", "trash"]
    );
    let active_entry = &entries[0];
    assert_eq!(active_entry.session.as_deref(), Some("active"));
    assert_eq!(active_entry.key, active.state_id);
    assert_eq!(
        active_entry.path,
        state_dir(&active).unwrap().to_str().unwrap()
    );
    assert_eq!(active_entry.bytes, 26);
    assert!(active_entry.modified > 0);
    assert_eq!(entries[1].key, orphan.state_id);
    assert!(entries[1].session.is_none());
    for (path, name) in [(deleted_trash, "deleted"), (renamed_trash, "after")] {
        assert_eq!(
            entries
                .iter()
                .find(|e| e.key == key(&path))
                .unwrap()
                .session
                .as_deref(),
            Some(name)
        );
    }
}

#[test]
fn deletion_rejects_owned_state_and_traversal_and_removes_only_requested_orphans() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let owned = session("owned");
    let live = seed(&owned);
    let sessions = [owned.clone()];
    assert!(
        delete_stored_state("orphan", &owned.state_id, &sessions)
            .unwrap_err()
            .to_string()
            .contains("still owned")
    );
    for kind in ["active", "unknown", ""] {
        assert!(delete_stored_state(kind, &owned.state_id, &sessions).is_err());
    }
    for bad in [
        "",
        ".",
        "..",
        "../escape",
        "/",
        ".trash",
        ".deleting",
        "one/two",
    ] {
        for kind in ["orphan", "trash"] {
            assert!(delete_stored_state(kind, bad, &sessions).is_err());
        }
        restore_stored_state(bad, &sessions).unwrap_err();
    }
    assert_eq!(fs::read(live.join("home/memory")).unwrap(), b"remember me");
    let orphan = session("orphan");
    let orphan_path = seed(&orphan);
    delete_stored_state("orphan", &orphan.state_id, &sessions).unwrap();
    assert!(!orphan_path.exists());
    assert!(live.exists());
    assert!(delete_stored_state("orphan", "missing", &sessions).is_err());
}

#[test]
fn purge_removes_only_old_trash_and_empty_trash_preserves_its_root() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    assert_eq!(empty_trash().unwrap(), 0);
    assert_eq!(purge_trash().unwrap(), 0);
    let dormant = session("dormant");
    let live = seed(&dormant);
    age(&live, 30);
    let old = session("old");
    seed(&old);
    let old_trash = trash_state(&old, "reset").unwrap().unwrap();
    age(&old_trash, 15);
    let recent = session("recent");
    seed(&recent);
    let recent_trash = trash_state(&recent, "reset").unwrap().unwrap();
    let old_file = trash_root().join("old-file");
    fs::write(&old_file, "old").unwrap();
    age(&old_file, 15);
    let future = trash_root().join("future");
    fs::write(&future, "future").unwrap();
    fs::File::open(&future)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(3600))
        .unwrap();
    let expired = detach_expired_trash().unwrap();
    assert_eq!(expired.entries(), 2);
    // Detached at once; the trees wait for removal outside the session boundary.
    assert!(!old_trash.exists() && !old_file.exists());
    assert_eq!(detached_entry_count(), 2);
    assert_eq!(expired.remove().unwrap(), 2);
    assert_eq!(detached_entry_count(), 0);
    // Nothing expired: no detachment directory is made.
    assert_eq!(detach_expired_trash().unwrap().entries(), 0);
    assert!(fs::read_dir(detached_root()).unwrap().next().is_none());
    assert!(recent_trash.exists() && future.exists() && live.exists());
    assert_eq!(empty_trash().unwrap(), 2);
    assert!(trash_root().is_dir() && live.is_dir());
    assert_eq!(empty_trash().unwrap(), 0);
}

#[cfg(unix)]
#[test]
fn inventory_and_deletion_do_not_follow_symlinks() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    let outside = root.join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("keep"), "external data").unwrap();
    fs::create_dir_all(trash_root()).unwrap();
    for (kind, base) in [("orphan", state_root()), ("trash", trash_root())] {
        for (name, target) in [
            ("link", outside.clone()),
            ("dangling", root.join("missing")),
        ] {
            let path = base.join(name);
            std::os::unix::fs::symlink(&target, &path).unwrap();
            assert_eq!(tree_size(&path), fs::symlink_metadata(&path).unwrap().len());
            let entries = measured(stored_states(&[]));
            let row = entries
                .iter()
                .find(|row| row.kind == kind && row.key == name)
                .unwrap();
            assert_eq!(row.bytes, fs::symlink_metadata(&path).unwrap().len());
            assert!(row.session.is_none());
            delete_stored_state(kind, name, &[]).unwrap();
            fs::symlink_metadata(&path).unwrap_err();
            assert_eq!(fs::read(outside.join("keep")).unwrap(), b"external data");
        }
    }
    std::os::unix::fs::symlink(&outside, trash_root().join("link")).unwrap();
    assert_eq!(empty_trash().unwrap(), 1);
    assert_eq!(fs::read(outside.join("keep")).unwrap(), b"external data");
    assert_eq!(tree_size(&root.join("missing")), 0);
}

#[cfg(unix)]
#[test]
fn removal_repairs_owner_read_only_directories_without_following_links() {
    use std::os::unix::fs::PermissionsExt;
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    let outside = root.join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::set_permissions(&outside, fs::Permissions::from_mode(0o555)).unwrap();
    let make_read_only = |base: &Path| {
        let module = base.join("pkg/mod/example.com@v1.0.0");
        fs::create_dir_all(&module).unwrap();
        fs::write(module.join("go.mod"), "module example.com").unwrap();
        std::os::unix::fs::symlink(&outside, module.join("outside")).unwrap();
        for dir in [module, base.join("pkg/mod"), base.join("pkg")] {
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
        }
    };
    let s = session("gopher");
    let live = seed(&s);
    make_read_only(&live.join("home"));
    let trashed = trash_state(&s, "reset").unwrap().unwrap();
    delete_stored_state("trash", key(&trashed), &[]).unwrap();
    assert!(!trashed.exists());

    // A tree a crashed run left in `.deleting`.
    let leftover = detached_root().join("leftover");
    fs::create_dir_all(&leftover).unwrap();
    make_read_only(&leftover);
    for leftover in leftover_detachments().unwrap() {
        leftover.remove().unwrap();
    }
    assert_eq!(fs::read_dir(detached_root()).unwrap().count(), 0);
    assert_eq!(
        fs::metadata(&outside).unwrap().permissions().mode() & 0o777,
        0o555
    );
}

#[cfg(unix)]
#[test]
fn owner_access_repair_reaches_unlistable_directories_and_refuses_links() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let mode = |path: &Path| fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777;
    let outside = dir.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::set_permissions(&outside, fs::Permissions::from_mode(0o500)).unwrap();
    let tree = dir.path().join("tree");
    let sealed = tree.join("sealed");
    fs::create_dir_all(sealed.join("inner")).unwrap();
    std::os::unix::fs::symlink(&outside, tree.join("link")).unwrap();
    fs::set_permissions(sealed.join("inner"), fs::Permissions::from_mode(0o500)).unwrap();
    fs::set_permissions(&sealed, fs::Permissions::from_mode(0o000)).unwrap();
    fs::set_permissions(&tree, fs::Permissions::from_mode(0o500)).unwrap();

    grant_owner_access(&tree.join("link"));
    assert_eq!(mode(&outside), 0o500, "a starting link is not followed");
    grant_owner_access(&tree);
    assert_eq!(mode(&tree), 0o700);
    assert_eq!(mode(&sealed), 0o700, "unreadable, changed through /proc");
    assert_eq!(mode(&sealed.join("inner")), 0o700);
    assert_eq!(mode(&outside), 0o500, "a nested link is not followed");
    fs::set_permissions(&outside, fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn dropped_detachments_are_removed() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let s = session("abandoned");
    seed(&s);
    let trashed = trash_state(&s, "reset").unwrap().unwrap();
    let detached = detach_trash().unwrap();
    assert!(!trashed.exists());
    assert_eq!(fs::read_dir(detached_root()).unwrap().count(), 1);
    // No runtime here, so the removal runs inline.
    drop(detached);
    assert_eq!(fs::read_dir(detached_root()).unwrap().count(), 0);
}

#[test]
fn background_removal_outlives_runtime_shutdown() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    for name in ["swept-a", "swept-b"] {
        fs::create_dir_all(detached_root().join(name).join("tree")).unwrap();
    }
    // Hold removals as a huge tree would: one swept at startup, one dropped.
    let gate = REMOVAL_GATE.lock().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async {
        let leftovers = leftover_detachments().unwrap();
        assert_eq!(leftovers.len(), 2);
        let mut leftovers = leftovers.into_iter();
        drop(leftovers.next());
        remove_in_background(leftovers.collect());
    });
    let started = std::time::Instant::now();
    runtime.shutdown_timeout(Duration::from_secs(60));
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "shutdown waited for removal"
    );
    assert_eq!(fs::read_dir(detached_root()).unwrap().count(), 2);
    drop(gate);
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while fs::read_dir(detached_root()).unwrap().count() > 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "removal never finished"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn missing_and_ephemeral_state_cleanup_is_idempotent() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let s = session("ephemeral");
    assert!(trash_state(&s, "reset").unwrap().is_none());
    remove_ephemeral_state(&s).unwrap();
    let live = seed(&s);
    remove_ephemeral_state(&s).unwrap();
    remove_ephemeral_state(&s).unwrap();
    assert!(!live.exists());
}

#[test]
fn trash_inventory_ignores_linked_metadata_and_refuses_linked_root() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    let s = session("external owner");
    let external = root.join("external");
    fs::create_dir_all(&external).unwrap();
    let metadata = external.join(TRASH_SESSION);
    fs::write(&metadata, toml::to_string(&s).unwrap()).unwrap();
    fs::create_dir_all(trash_root().join("item")).unwrap();
    std::os::unix::fs::symlink(&metadata, trash_root().join("item").join(TRASH_SESSION)).unwrap();
    std::os::unix::fs::symlink(&external, trash_root().join("link")).unwrap();
    let entries = measured(stored_states(&[]));
    assert_eq!(entries.len(), 2);
    assert!(entries.iter().all(|row| row.session.is_none()));
    assert_eq!(
        entries.iter().find(|row| row.key == "link").unwrap().bytes,
        fs::symlink_metadata(trash_root().join("link"))
            .unwrap()
            .len()
    );
    fs::remove_dir_all(trash_root()).unwrap();
    std::os::unix::fs::symlink(&external, trash_root()).unwrap();
    purge_trash().unwrap_err();
    empty_trash().unwrap_err();
    assert!(stored_states(&[]).is_empty());
    assert!(metadata.is_file());
}

#[test]
fn trash_cleanup_propagates_non_missing_root_errors() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    fs::create_dir_all(state_root()).unwrap();
    fs::write(trash_root(), "not a directory").unwrap();
    purge_trash().unwrap_err();
}

#[test]
fn identity_inventory_includes_retained_metadata_without_walking_private_contents() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let active = session("active");
    let archived = session("archived");
    seed(&active);
    seed(&archived);
    let trash = trash_state(&archived, "archived").unwrap().unwrap();
    // The metadata is authoritative even after an offline operator renames its key.
    let renamed = trash.with_file_name("operator-renamed-entry");
    fs::rename(trash, &renamed).unwrap();
    std::os::unix::fs::symlink(
        "/unreadable-private-target",
        state_dir(&active).unwrap().join("private-link"),
    )
    .unwrap();
    let ids = retained_state_identities().unwrap();
    assert!(ids.contains(&active.state_id));
    assert!(ids.contains(&archived.state_id));
    fs::write(renamed.join(TRASH_SESSION), "invalid [").unwrap();
    retained_state_identities().unwrap_err();
}

#[test]
fn trash_metadata_from_another_version_keeps_its_identity_and_restores() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let archived = session("archived");
    seed(&archived);
    let trash = trash_state(&archived, "archived").unwrap().unwrap();
    let metadata = trash.join(TRASH_SESSION);
    let mut document: toml::Table =
        toml::from_str(&fs::read_to_string(&metadata).unwrap()).unwrap();
    document["permissions"]
        .as_table_mut()
        .unwrap()
        .insert("host_commands".into(), toml::Value::Array(Vec::new()));
    fs::write(&metadata, toml::to_string(&document).unwrap()).unwrap();

    assert!(
        retained_state_identities()
            .unwrap()
            .contains(&archived.state_id)
    );
    assert_eq!(trashed_session(key(&trash)).unwrap().name, "archived");
    assert_eq!(restore_stored_state(key(&trash), &[]).unwrap(), "archived");
}

#[test]
fn private_paths_cannot_escape_the_identity_root() {
    for identity in ["1111111111111111", "2222222222222222"] {
        for host in [
            "/tmp/../../../../tmp/example",
            "/home/user/../secret",
            "relative",
        ] {
            private_path(identity, host).unwrap_err();
        }
        let path = private_path(identity, "/tmp/example").unwrap();
        assert!(path.starts_with(state_root().join(identity)));
    }
    assert_ne!(
        private_path("1111111111111111", "/tmp/example").unwrap(),
        private_path("2222222222222222", "/tmp/example").unwrap()
    );
}

#[test]
fn detached_entries_leave_inventory_at_once_and_startup_sweeps_leftovers() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let orphan = session("orphan");
    let orphan_path = seed(&orphan);
    let trashed = session("trashed");
    seed(&trashed);
    let archive = trash_state(&trashed, "reset").unwrap().unwrap();

    let mut orphan_detached = detach_stored_state("orphan", &orphan.state_id, &[]).unwrap();
    let trash_detached = detach_trash().unwrap();
    assert!(!orphan_path.exists() && !archive.exists());
    assert!(stored_states(&[]).is_empty());
    restore_stored_state(&archive.file_name().unwrap().to_string_lossy(), &[]).unwrap_err();
    assert!(retained_state_identities().unwrap().is_empty());

    // The process dies holding the detachment, so startup finds the staging tree.
    orphan_detached.dir = None;
    assert_eq!(trash_detached.remove().unwrap(), 1);
    assert_eq!(fs::read_dir(detached_root()).unwrap().count(), 1);
    for _ in 0..2 {
        for leftover in leftover_detachments().unwrap() {
            leftover.remove().unwrap();
        }
        assert_eq!(fs::read_dir(detached_root()).unwrap().count(), 0);
    }
    assert!(stored_states(&[]).is_empty());
}
