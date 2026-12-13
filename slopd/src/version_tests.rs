use super::{Source, development, ref_watch_path, resolve, source};

#[test]
fn date_tags_are_untagged_builds() {
    assert_eq!(
        resolve("0.0.1", Some("20260827"), Some("abc123"), "20990101"),
        "0.0.1-20990101-abc123"
    );
}

#[test]
fn release_tags_preserve_their_semver() {
    assert_eq!(
        resolve("0.0.1", Some("v0.0.1"), Some("abc123"), "20260827"),
        "0.0.1"
    );
}

#[test]
fn bare_versions_are_not_release_tags() {
    assert_eq!(
        resolve("0.0.1", Some("0.0.1"), Some("abc123"), "20260827"),
        "0.0.1-20260827-abc123"
    );
}

#[test]
fn invalid_release_tags_keep_the_commit_identity() {
    assert_eq!(
        resolve("0.0.1", Some("v1.2"), Some("abc123"), "20260827"),
        "0.0.1-20260827-abc123"
    );
    assert_eq!(
        resolve("0.0.1", Some("v0.00.1"), Some("abc123"), "20260827"),
        "0.0.1-20260827-abc123"
    );
}

#[test]
fn untagged_git_builds_keep_the_package_version_base() {
    assert_eq!(
        resolve("0.0.1", None, Some("abc123"), "20260827"),
        "0.0.1-20260827-abc123"
    );
}

#[test]
fn an_empty_hash_keeps_the_package_fallback() {
    assert_eq!(resolve("0.0.1", None, Some("  "), "20260827"), "0.0.1");
}

#[test]
fn gitless_trees_use_the_package_fallback() {
    assert_eq!(resolve("0.0.1", None, None, "20260827"), "0.0.1");
}

#[test]
fn debug_builds_do_not_read_git() {
    assert_eq!(source(None, "debug"), Source::Development);
    assert_eq!(source(Some("  "), "debug"), Source::Development);
    assert_eq!(development("0.0.1"), "0.0.1-dev");
}

#[test]
fn release_builds_stamp_git_state() {
    assert_eq!(source(None, "release"), Source::Git);
}

#[test]
fn an_explicit_version_wins_in_every_profile() {
    for profile in ["debug", "release"] {
        assert_eq!(
            source(Some(" 1.2.3 "), profile),
            Source::Explicit("1.2.3".to_owned())
        );
    }
}

#[test]
fn watched_branch_refs_are_never_missing() {
    let root = tempfile::tempdir().unwrap();
    let git_dir = root.path();
    let heads = git_dir.join("refs/heads");
    std::fs::create_dir_all(&heads).unwrap();
    let loose = heads.join("main");
    std::fs::write(&loose, "0000\n").unwrap();

    assert_eq!(ref_watch_path(git_dir, &loose), Some(loose.clone()));
    // A packed branch, even one nested under a pruned directory, falls back to
    // the nearest directory that still exists.
    assert_eq!(
        ref_watch_path(git_dir, &heads.join("feature/x")),
        Some(heads.clone())
    );
    // Never the Git directory itself, nor anything outside it.
    std::fs::remove_dir_all(git_dir.join("refs")).unwrap();
    assert_eq!(ref_watch_path(git_dir, &heads.join("main")), None);
    assert_eq!(ref_watch_path(&git_dir.join("worktrees"), git_dir), None);
}
