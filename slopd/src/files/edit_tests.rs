use super::{save, save_with};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
};

#[test]
fn saves_through_an_internal_symlink_and_rejects_stale_or_external_edits() {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("file");
    let link = root.path().join("link");
    fs::write(&target, "old\r\n").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o750)).unwrap();
    symlink(&target, &link).unwrap();
    save(root.path(), &link, "old\r\n", "new\r\n").unwrap();
    assert!(link.is_symlink());
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o750
    );
    assert!(save(root.path(), &link, "old\r\n", "stale").is_err());
    let outside = tempfile::tempdir().unwrap();
    assert!(save(outside.path(), &target, "new\r\n", "outside").is_err());
    assert_eq!(fs::read(&target).unwrap(), b"new\r\n");
}

#[test]
fn saving_a_hard_linked_file_keeps_its_other_names() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("file");
    let twin = root.path().join("twin");
    fs::write(&file, "old\n").unwrap();
    fs::hard_link(&file, &twin).unwrap();
    save(root.path(), &file, "old\n", "new and longer\n").unwrap();
    assert_eq!(fs::read(&twin).unwrap(), b"new and longer\n");
    save(root.path(), &twin, "new and longer\n", "short\n").unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"short\n");
    assert!(save(root.path(), &file, "old\n", "stale").is_err());
}

#[test]
fn an_agents_write_while_the_save_syncs_is_kept_and_fails_the_save() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("file");
    fs::write(&file, "old\n").unwrap();
    let save_during = |original: &str, write: &dyn Fn()| {
        save_with(root.path(), &file, original, "editor\n", |temp| {
            temp.sync_all()?;
            write();
            Ok(())
        })
    };

    // In place, as an agent's append.
    let error = save_during("old\n", &|| {
        fs::write(&file, "agent, longer\n").unwrap();
        // Coarse timestamps can leave the change time as it was.
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    })
    .unwrap_err();
    assert!(error.to_string().contains("changed during save"), "{error}");
    assert_eq!(fs::read(&file).unwrap(), b"agent, longer\n");

    // By rename: another inode.
    save_during("agent, longer\n", &|| {
        let replacement = root.path().join("replacement");
        fs::write(&replacement, "renamed\n").unwrap();
        fs::rename(&replacement, &file).unwrap();
    })
    .unwrap_err();
    assert_eq!(fs::read(&file).unwrap(), b"renamed\n");

    save_during("renamed\n", &|| {}).unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"editor\n");
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
}
