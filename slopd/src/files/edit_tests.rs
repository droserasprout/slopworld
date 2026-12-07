use super::save;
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
