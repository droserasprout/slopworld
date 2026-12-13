use super::*;

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|arg| (*arg).to_owned()).collect()
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// `git config --global` writes a lock file and renames it over `~/.gitconfig`; the kernel
/// then detaches the read-only bind on the old dentry in every sandbox (SW-230 comment 537).
#[test]
fn file_protected_in_place_lapses_when_the_host_renames_over_it() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join(".gitconfig");
    std::fs::write(&file, "[user]\n").unwrap();
    let pins = from_args(&args(&[
        "bwrap",
        "--bind",
        "/",
        "/",
        "--tmpfs",
        "/tmp",
        "--ro-bind",
        &text(&file),
        &text(&file),
    ]));
    assert_eq!(
        pins.len(),
        1,
        "source and mount point are one file: {pins:?}"
    );
    assert!(!pins[0].lapsed());

    // An in-place write keeps the inode and the mount.
    std::fs::write(&file, "[user]\nname = a\n").unwrap();
    assert!(!pins[0].lapsed());

    let lock = root.path().join(".gitconfig.lock");
    std::fs::write(&lock, "[core]\n").unwrap();
    std::fs::rename(&lock, &file).unwrap();
    assert!(pins[0].lapsed());

    std::fs::remove_file(&file).unwrap();
    assert!(pins[0].lapsed(), "a removed file lapses too");
}

/// A profile file bound over a home file depends on both: the host CLI renaming the home
/// file detaches the mount, and replacing the profile copy leaves the sandbox on the old one.
#[test]
fn file_bound_over_another_pins_its_source_and_its_mount_point() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("profile.json");
    let target = root.path().join("home.json");
    std::fs::write(&source, "{}").unwrap();
    std::fs::write(&target, "{}").unwrap();
    let pins = from_args(&args(&[
        "--bind",
        "/",
        "/",
        "--bind",
        &text(&source),
        &text(&target),
    ]));
    let paths: Vec<&str> = pins.iter().map(|pin| pin.path.as_str()).collect();
    let mut expected = vec![text(&source), text(&target)];
    expected.sort();
    assert_eq!(paths, expected);
}

/// A mount point bwrap makes inside a tmpfs is not a host dentry: only the source counts.
/// The daemon config binds (inside the protected config tmpfs) and the private resolver
/// (inside its covered directory) are such binds.
#[test]
fn mount_point_inside_a_tmpfs_pins_only_the_source() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("config.toml");
    let target = root.path().join("guest").join("config.toml");
    std::fs::write(&source, "").unwrap();
    let pins = from_args(&args(&[
        "--bind",
        "/",
        "/",
        "--perms",
        "0700",
        "--tmpfs",
        &text(&root.path().join("guest")),
        "--ro-bind",
        &text(&source),
        &text(&target),
    ]));
    assert_eq!(
        pins.iter().map(|pin| pin.path.clone()).collect::<Vec<_>>(),
        vec![text(&source)]
    );
}

/// The latest mount over an ancestor decides where a mount point lives, even when an
/// earlier, deeper tmpfs covered it: a directory bind maps it back to a host dentry.
#[test]
fn latest_covering_mount_maps_the_mount_point_to_its_host_dentry() {
    let root = tempfile::tempdir().unwrap();
    let host_dir = root.path().join("persistent");
    std::fs::create_dir_all(host_dir.join("sub")).unwrap();
    let dentry = host_dir.join("sub/socket.conf");
    std::fs::write(&dentry, "").unwrap();
    let source = root.path().join("source.conf");
    std::fs::write(&source, "").unwrap();
    let guest = root.path().join("guest");
    let pins = from_args(&args(&[
        "--tmpfs",
        &text(&guest.join("sub")),
        "--bind",
        &text(&host_dir),
        &text(&guest),
        "--ro-bind",
        &text(&source),
        &text(&guest.join("sub/socket.conf")),
    ]));
    let mut expected = vec![text(&dentry), text(&source)];
    expected.sort();
    assert_eq!(
        pins.iter().map(|pin| pin.path.clone()).collect::<Vec<_>>(),
        expected
    );
}

/// Directory binds, sockets and missing sources need no pin; option values are skipped.
#[test]
fn only_regular_file_binds_are_pinned() {
    let root = tempfile::tempdir().unwrap();
    let pins = from_args(&args(&[
        "--uid",
        "1000",
        "--bind",
        &text(root.path()),
        &text(root.path()),
        "--ro-bind-try",
        "/nonexistent/slopd-pin",
        "/nonexistent/slopd-pin",
        "--perms",
        "0700",
        "--dir",
        "/tmp/tmux-1000",
    ]));
    assert!(pins.is_empty(), "{pins:?}");
}

#[test]
fn lapsed_reads_the_recorded_pins_and_tolerates_a_launch_without_any() {
    let Some(_root) = crate::test_support::isolated() else {
        return;
    };
    let session = SessionCfg::named("pins").with_state_id("pins-state");
    assert_eq!(lapsed(&session).unwrap(), Vec::<String>::new());

    let files = tempfile::tempdir().unwrap();
    let kept = files.path().join("kept");
    let replaced = files.path().join("replaced");
    std::fs::write(&kept, "").unwrap();
    std::fs::write(&replaced, "").unwrap();
    let pins = from_args(&args(&[
        "--bind",
        "/",
        "/",
        "--ro-bind",
        &text(&kept),
        &text(&kept),
        "--ro-bind",
        &text(&replaced),
        &text(&replaced),
    ]));
    std::fs::create_dir_all(crate::sandbox::state_dir(&session).unwrap()).unwrap();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(save(&session, pins))
        .unwrap();
    assert_eq!(lapsed(&session).unwrap(), Vec::<String>::new());

    let temp = files.path().join("replaced.tmp");
    std::fs::write(&temp, "new").unwrap();
    std::fs::rename(&temp, &replaced).unwrap();
    assert_eq!(lapsed(&session).unwrap(), vec![text(&replaced)]);
}

/// Host mode with resolved binds the host's own stub onto itself; resolved renames over it on
/// every network change, and the detached mount shows the same host file. Never a lapse.
#[test]
fn the_hosts_own_resolver_is_never_pinned() {
    let stub = "/run/systemd/resolve/stub-resolv.conf";
    assert!(crate::sandbox::bind::resolver_service_file(Path::new(stub)));
    assert!(!crate::sandbox::bind::resolver_service_file(Path::new(
        "/etc/resolv.conf"
    )));
    let pins = from_args(&args(&["--bind", "/", "/", "--ro-bind", stub, stub]));
    assert!(pins.is_empty(), "{pins:?}");
}
