use super::*;
use crate::test_support::run_git;

fn repository(root: &Path) -> PathBuf {
    let repo = root.join("repo");
    std::fs::create_dir(&repo).unwrap();
    run_git(&repo, &["init", "-q"]);
    run_git(
        &repo,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "initial",
        ],
    );
    repo
}

fn modes(mounts: &[ResolvedMount]) -> Vec<(String, MountMode)> {
    mounts
        .iter()
        .map(|m| {
            assert_eq!(
                m.host_dir, m.guest_dir,
                "protection binds a path onto itself"
            );
            (m.host_dir.clone(), m.mode)
        })
        .collect()
}

fn at(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[test]
fn a_primary_checkout_pins_git_and_protects_hooks_and_config() {
    let root = crate::test_support::fixture("repo-guard-primary");
    let repo = repository(&root);
    let git = repo.join(".git");
    // A repository without hooks gets an empty directory, so none can be created later.
    std::fs::remove_dir_all(git.join("hooks")).unwrap();

    let mounts = mounts(&at(&repo), &[]).unwrap();

    assert_eq!(
        modes(&mounts),
        [
            (at(&git), MountMode::Rw),
            (at(&git.join("hooks")), MountMode::Ro),
            (at(&git.join("config")), MountMode::Ro),
            (at(&git.join("config.worktree")), MountMode::Ro),
        ]
    );
    assert!(git.join("hooks").is_dir());
    assert_eq!(std::fs::read(git.join("config.worktree")).unwrap(), b"");
    // Repeated launches reuse the placeholders instead of failing on them.
    assert_eq!(
        modes(&mounts),
        modes(&super::mounts(&at(&repo), &[]).unwrap())
    );
}

#[test]
fn a_linked_checkout_protects_its_pointers_and_every_sibling_worktree() {
    let root = crate::test_support::fixture("repo-guard-linked");
    let repo = repository(&root);
    let linked = root.join("linked");
    let sibling = root.join("sibling");
    run_git(
        &repo,
        &["worktree", "add", "-q", "-b", "linked", &at(&linked)],
    );
    run_git(
        &repo,
        &["worktree", "add", "-q", "-b", "sibling", &at(&sibling)],
    );
    let common = repo.join(".git").canonicalize().unwrap();
    let gitdir = common.join("worktrees/linked");
    let sibling_gitdir = common.join("worktrees/sibling");

    let mounts = mounts(&at(&linked), &[gitdir.clone(), common.clone()]).unwrap();

    assert_eq!(
        modes(&mounts),
        [
            (at(&linked.join(".git")), MountMode::Ro),
            (at(&common.join("hooks")), MountMode::Ro),
            (at(&common.join("config")), MountMode::Ro),
            (at(&common.join("config.worktree")), MountMode::Ro),
            (at(&gitdir.join("commondir")), MountMode::Ro),
            (at(&gitdir.join("config.worktree")), MountMode::Ro),
            (at(&sibling_gitdir.join("commondir")), MountMode::Ro),
            (at(&sibling_gitdir.join("config.worktree")), MountMode::Ro),
        ]
    );
    // The common directory stays writable: only named files are covered, never it.
    assert!(!mounts.iter().any(|m| Path::new(&m.host_dir) == common));
}

#[test]
fn a_directory_that_is_not_a_repository_needs_no_protection() {
    let root = crate::test_support::fixture("repo-guard-plain");
    assert!(mounts(&at(&root), &[]).unwrap().is_empty());
    assert!(!root.join(".git").exists());
}

#[test]
fn linked_hooks_or_config_fail_the_launch() {
    let root = crate::test_support::fixture("repo-guard-links");
    let repo = repository(&root);
    let git = repo.join(".git");
    let elsewhere = root.join("hooks-elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::fs::remove_dir_all(git.join("hooks")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, git.join("hooks")).unwrap();
    let Err(error) = mounts(&at(&repo), &[]) else {
        panic!("a linked guard path must fail the launch");
    };
    assert!(format!("{error:#}").contains("symbolic link"), "{error:#}");

    std::fs::remove_file(git.join("hooks")).unwrap();
    std::fs::rename(git.join("config"), root.join("config")).unwrap();
    std::os::unix::fs::symlink(root.join("config"), git.join("config")).unwrap();
    let Err(error) = mounts(&at(&repo), &[]) else {
        panic!("a linked guard path must fail the launch");
    };
    assert!(format!("{error:#}").contains("symbolic link"), "{error:#}");
}
