use super::*;
use std::os::unix::fs::symlink;

fn mode(path: &Path) -> u32 {
    std::fs::symlink_metadata(path).unwrap().mode() & 0o777
}

fn set_mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
}

/// A place for the root, whose parent stands in for `/tmp`.
fn fixture(tag: &str) -> (crate::test_support::Fixture, PathBuf) {
    let parent = crate::test_support::fixture(tag);
    let root = parent.join("slopworld");
    (parent, root)
}

#[test]
fn new_directories_are_private_and_never_reuse_a_taken_name() {
    let (_parent, root) = fixture("temp-dirs-claim");
    let dir = root.join("run");
    let claimed = claim(&root, &dir).unwrap().unwrap();
    assert_eq!((mode(&root), mode(&dir)), (0o700, 0o700));
    assert!(claim(&root, &dir).unwrap().is_none());

    // An errand that never starts leaves its name free, a live one keeps its directory.
    drop(claimed);
    assert!(!dir.exists());
    claim(&root, &dir).unwrap().unwrap().keep();
    assert!(dir.is_dir());

    // Files, and links to anywhere, take a name too.
    std::fs::write(root.join("file"), "").unwrap();
    symlink("/nowhere", root.join("link")).unwrap();
    assert!(claim(&root, &root.join("file")).unwrap().is_none());
    assert!(claim(&root, &root.join("link")).unwrap().is_none());
}

#[test]
fn a_loose_root_is_closed_and_its_projects_reopen() {
    let (_parent, root) = fixture("temp-dirs-loose");
    let dir = root.join("scratch");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("notes"), "kept").unwrap();
    for loose in [0o755, 0o775, 0o777] {
        set_mode(&root, loose);
        open(&root, &dir).unwrap();
        assert_eq!(mode(&root), 0o700, "from {loose:o}");
    }
    assert_eq!(std::fs::read_to_string(dir.join("notes")).unwrap(), "kept");

    // Cleaning `/tmp` can take the project, or everything.
    std::fs::remove_dir_all(&dir).unwrap();
    open(&root, &dir).unwrap();
    assert!(dir.is_dir());
    std::fs::remove_dir_all(&root).unwrap();
    open(&root, &dir).unwrap();
    assert_eq!((mode(&root), mode(&dir)), (0o700, 0o700));
}

#[test]
fn a_link_or_file_in_place_of_the_root_is_refused() {
    let (parent, root) = fixture("temp-dirs-root");
    let planted = parent.join("planted");
    std::fs::create_dir_all(planted.join("run")).unwrap();
    set_mode(&planted, 0o777);
    symlink(&planted, &root).unwrap();
    let dir = root.join("run");
    let refusals = |why: &str| {
        for error in [
            claim(&root, &dir).unwrap_err(),
            open(&root, &dir).unwrap_err(),
            verify(&root, &dir).unwrap_err(),
        ] {
            let error = error.to_string();
            assert!(error.contains(root.to_str().unwrap()), "{error}");
            assert!(
                error.contains(why) && error.contains("Remove it"),
                "{error}"
            );
        }
    };
    refusals("symbolic link");
    // The link's target keeps its mode: nothing followed it.
    assert_eq!(mode(&planted), 0o777);
    std::fs::remove_file(&root).unwrap();
    std::fs::write(&root, "").unwrap();
    refusals("not a directory");
}

#[test]
fn a_reopened_project_directory_must_be_real() {
    let (parent, root) = fixture("temp-dirs-project");
    let planted = parent.join("planted");
    std::fs::create_dir_all(planted.join("checkout")).unwrap();
    std::fs::create_dir(&root).unwrap();
    let dir = root.join("run");
    symlink(&planted, &dir).unwrap();
    for error in [
        open(&root, &dir).unwrap_err(),
        // A checkout or a shell's last directory inside the project.
        verify(&root, &dir.join("checkout")).unwrap_err(),
    ] {
        let error = error.to_string();
        assert!(error.contains(dir.to_str().unwrap()), "{error}");
        assert!(error.contains("symbolic link"), "{error}");
    }
    // Directories outside the root are not this module's business.
    verify(&root, &planted).unwrap();
}

#[test]
fn a_directory_of_another_user_is_refused() {
    // Only root owns it, and tests run as an ordinary user.
    let foreign = Path::new("/usr");
    if std::fs::symlink_metadata(foreign).unwrap().uid() == nix::unistd::geteuid().as_raw() {
        return;
    }
    let before = mode(foreign);
    for error in [
        secure_root(foreign).unwrap_err(),
        check_own(foreign).unwrap_err(),
    ] {
        let error = error.to_string();
        assert!(error.contains(foreign.to_str().unwrap()), "{error}");
        assert!(error.contains("belongs to another user"), "{error}");
    }
    assert_eq!(mode(foreign), before);
}

#[test]
fn an_ended_errand_leaves_no_empty_directory() {
    let (_parent, root) = fixture("temp-dirs-empty");
    let (empty, used) = (root.join("empty"), root.join("used"));
    for dir in [&empty, &used] {
        open(&root, dir).unwrap();
        remove_empty(&root, dir);
        assert!(!dir.exists());
    }
    open(&root, &used).unwrap();
    std::fs::write(used.join("report"), "kept").unwrap();
    remove_empty(&root, &used);
    assert!(used.join("report").exists());
}
