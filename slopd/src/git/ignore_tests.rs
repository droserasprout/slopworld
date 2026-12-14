use super::*;
use crate::test_support::{fixture, run_git};

const TIMEOUT: Duration = Duration::from_secs(10);

/// A repository that ignores `/target` at its root, asked from its subfolder `sub`.
fn subfolder(tag: &str) -> (crate::test_support::Fixture, std::path::PathBuf) {
    let dir = fixture(tag);
    run_git(&dir, &["init", "-q"]);
    std::fs::write(dir.join(".gitignore"), "/target\nbuild/\n").unwrap();
    let sub = dir.join("sub");
    std::fs::create_dir(&sub).unwrap();
    (dir, sub)
}

#[tokio::test]
async fn names_starting_with_a_colon_are_paths_not_pathspec_magic() {
    let (_dir, sub) = subfolder("git-ignore-magic");
    let names: [&[u8]; 4] = [b":(top)target", b":!x", b":^x", b"build/"];
    let ignored = ignored(&sub, names, TIMEOUT).await;
    // `:(top)target` is not the root's ignored `/target`, and `:!x` does not fail the
    // question for the folder that is ignored next to it.
    assert_eq!(ignored, Some(vec![b"build/".to_vec()]));
}

#[tokio::test]
async fn an_empty_question_needs_no_git() {
    let dir = fixture("git-ignore-empty");
    let names: [&[u8]; 0] = [];
    assert_eq!(ignored(&dir, names, TIMEOUT).await, Some(Vec::new()));
}

#[tokio::test]
async fn outside_a_repository_git_cannot_tell() {
    let dir = fixture("git-ignore-outside");
    let names: [&[u8]; 1] = [b"x"];
    assert_eq!(ignored(&dir, names, TIMEOUT).await, None);
}

#[test]
fn an_echo_without_the_prefix_or_terminator_is_not_trusted() {
    assert_eq!(parse(b""), Some(Vec::new()));
    assert_eq!(
        parse(b"./a\0./b/\0"),
        Some(vec![b"a".to_vec(), b"b/".to_vec()])
    );
    assert_eq!(parse(b"./a"), None);
    assert_eq!(parse(b"a\0"), None);
    assert_eq!(parse(b"./a\0\0"), None);
}
