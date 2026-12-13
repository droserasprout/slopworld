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

fn at(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn mount(path: &Path, mode: MountMode) -> ResolvedMount {
    self_bind(path, mode, false)
}

fn listed(mounts: &[ResolvedMount]) -> Vec<(String, MountMode, bool)> {
    mounts
        .iter()
        .map(|m| {
            assert_eq!(
                m.host_dir, m.guest_dir,
                "fixtures and guards bind paths onto themselves"
            );
            (m.host_dir.clone(), m.mode, m.optional)
        })
        .collect()
}

fn position(mounts: &[ResolvedMount], path: &Path, mode: MountMode) -> usize {
    mounts
        .iter()
        .position(|m| Path::new(&m.guest_dir) == path && m.mode == mode)
        .unwrap_or_else(|| panic!("no {mode:?} mount at {}", path.display()))
}

fn guarded(dir: &Path, mut mounts: Vec<ResolvedMount>, metadata: &[PathBuf]) -> Vec<ResolvedMount> {
    apply(&mut mounts, &at(dir), metadata).unwrap();
    mounts
}

fn refused(dir: &Path) -> String {
    let Err(error) = apply(&mut vec![mount(dir, MountMode::Rw)], &at(dir), &[]) else {
        panic!("a guard path of this checkout that is a link must fail the launch");
    };
    format!("{error:#}")
}

#[test]
fn a_primary_checkout_pins_git_and_protects_hooks_and_config() {
    let root = crate::test_support::fixture("repo-guard-primary");
    let repo = repository(&root);
    let git = repo.join(".git");
    // A repository without hooks gets an empty directory, so none can be created later.
    std::fs::remove_dir_all(git.join("hooks")).unwrap();

    let mounts = guarded(&repo, vec![mount(&repo, MountMode::Rw)], &[]);

    assert_eq!(
        listed(&mounts),
        [
            (at(&repo), MountMode::Rw, false),
            (at(&git), MountMode::Rw, false),
            (at(&git.join("hooks")), MountMode::Ro, false),
            (at(&git.join("config")), MountMode::Ro, false),
            (at(&git.join("config.worktree")), MountMode::Ro, false),
        ]
    );
    assert!(git.join("hooks").is_dir());
    assert_eq!(std::fs::read(git.join("config.worktree")).unwrap(), b"");
    // Repeated launches reuse the placeholders instead of failing on them.
    let again = guarded(&repo, vec![mount(&repo, MountMode::Rw)], &[]);
    assert_eq!(listed(&mounts), listed(&again));
}

#[test]
fn a_linked_checkout_pins_every_worktree_entry_and_protects_its_pointers() {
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
    let worktrees = common.join("worktrees");
    let gitdir = worktrees.join("linked");
    let sibling_gitdir = worktrees.join("sibling");
    // The layout resolve_mounts builds for a worker: checkout, Git dir, common dir.
    let resolved = vec![
        mount(&linked, MountMode::Rw),
        mount(&gitdir, MountMode::Rw),
        mount(&common, MountMode::Rw),
    ];

    let mounts = guarded(&linked, resolved, &[gitdir.clone(), common.clone()]);

    assert_eq!(
        listed(&mounts),
        [
            (at(&linked), MountMode::Rw, false),
            (at(&gitdir), MountMode::Rw, false),
            (at(&common), MountMode::Rw, false),
            // Mount points cannot be renamed: an entry cannot be moved aside and rebuilt
            // with a planted commondir. A sibling's pin is `-try`: slopd may remove it.
            (at(&worktrees), MountMode::Rw, false),
            (at(&gitdir), MountMode::Rw, false),
            (at(&sibling_gitdir), MountMode::Rw, true),
            (at(&linked.join(".git")), MountMode::Ro, false),
            (at(&common.join("hooks")), MountMode::Ro, false),
            (at(&common.join("config")), MountMode::Ro, false),
            (at(&common.join("config.worktree")), MountMode::Ro, false),
            (at(&gitdir.join("commondir")), MountMode::Ro, false),
            (at(&gitdir.join("config.worktree")), MountMode::Ro, false),
            (at(&sibling_gitdir.join("commondir")), MountMode::Ro, true),
        ]
    );
    // slopd never writes placeholders into another agent's metadata; the sibling
    // checkout is not mounted here, so its pointer needs nothing.
    assert!(!sibling_gitdir.join("config.worktree").exists());
}

#[test]
fn a_primary_agent_cannot_redirect_worktrees_inside_its_checkout() {
    let root = crate::test_support::fixture("repo-guard-nested");
    let repo = repository(&root);
    std::fs::create_dir(repo.join(".worktrees")).unwrap();
    let checkout = repo.join(".worktrees/w");
    run_git(&repo, &["worktree", "add", "-q", "-b", "w", &at(&checkout)]);
    // Git records the canonical checkout path; the fixture root may be a link.
    let repo = repo.canonicalize().unwrap();
    let checkout = repo.join(".worktrees/w");
    let git = repo.join(".git");

    let mounts = guarded(&repo, vec![mount(&repo, MountMode::Rw)], &[]);

    let pointer = position(&mounts, &checkout.join(".git"), MountMode::Ro);
    assert!(mounts[pointer].optional);
    // Neither the checkout nor its parent can be renamed aside and rebuilt.
    let parent = position(&mounts, &repo.join(".worktrees"), MountMode::Rw);
    let pinned = position(&mounts, &checkout, MountMode::Rw);
    assert!(parent < pinned && pinned < pointer);
    let entries = position(&mounts, &git.join("worktrees"), MountMode::Rw);
    let entry = position(&mounts, &git.join("worktrees/w"), MountMode::Rw);
    assert!(position(&mounts, &git, MountMode::Rw) < entries && entries < entry);
    position(&mounts, &git.join("worktrees/w/commondir"), MountMode::Ro);
}

#[test]
fn a_hidden_or_read_only_git_dir_gets_no_guard() {
    let root = crate::test_support::fixture("repo-guard-hidden");
    let repo = repository(&root);
    let git = repo.join(".git");
    std::fs::remove_dir_all(git.join("hooks")).unwrap();
    for mode in [MountMode::Hide, MountMode::Ro] {
        let resolved = vec![mount(&repo, MountMode::Rw), mount(&git, mode)];
        let mounts = guarded(&repo, resolved, &[]);
        assert_eq!(mounts.len(), 2, "{mode:?}: {:?}", listed(&mounts));
    }
    // Nothing is created for a Git directory the agent cannot see or write.
    assert!(!git.join("hooks").exists());
}

#[test]
fn a_hidden_config_stays_hidden_under_the_pin() {
    let root = crate::test_support::fixture("repo-guard-hidden-config");
    let repo = repository(&root);
    let git = repo.join(".git");
    let config = git.join("config");
    let resolved = vec![mount(&repo, MountMode::Rw), mount(&config, MountMode::Hide)];

    let mounts = guarded(&repo, resolved, &[]);

    // The pin lands right after the checkout, so the user's hide still applies over it.
    assert_eq!(position(&mounts, &git, MountMode::Rw), 1);
    assert_eq!(position(&mounts, &config, MountMode::Hide), 2);
    assert!(
        !mounts
            .iter()
            .any(|m| Path::new(&m.guest_dir) == config && m.mode == MountMode::Ro)
    );
    position(&mounts, &git.join("hooks"), MountMode::Ro);
}

#[test]
fn a_directory_that_is_not_a_repository_needs_no_protection() {
    let root = crate::test_support::fixture("repo-guard-plain");
    let mounts = guarded(&root, vec![mount(&root, MountMode::Rw)], &[]);
    assert_eq!(mounts.len(), 1);
    assert!(!root.join(".git").exists());
}

#[test]
fn malformed_sibling_entries_are_skipped_but_own_links_fail_the_launch() {
    let root = crate::test_support::fixture("repo-guard-links");
    let repo = repository(&root);
    let git = repo.join(".git");
    // Any agent in the repository can plant these; they must not stop every launch.
    let planted = git.join("worktrees/zz");
    std::fs::create_dir_all(planted.join("commondir")).unwrap();
    std::os::unix::fs::symlink(root.join("elsewhere"), planted.join("config.worktree")).unwrap();
    let mounts = guarded(&repo, vec![mount(&repo, MountMode::Rw)], &[]);
    assert!(
        !mounts
            .iter()
            .any(|m| Path::new(&m.guest_dir).starts_with(&planted))
    );

    let elsewhere = root.join("hooks-elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::fs::remove_dir_all(git.join("hooks")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, git.join("hooks")).unwrap();
    assert!(refused(&repo).contains("symbolic link"));

    std::fs::remove_file(git.join("hooks")).unwrap();
    std::fs::rename(git.join("config"), root.join("config")).unwrap();
    std::os::unix::fs::symlink(root.join("config"), git.join("config")).unwrap();
    assert!(refused(&repo).contains("symbolic link"));
}
