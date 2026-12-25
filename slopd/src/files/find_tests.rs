use super::*;
use crate::test_support::fixture;

fn write(root: &Path, paths: &[&str]) {
    for path in paths {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, "").unwrap();
    }
}

/// The paths in `listing` that match, best first.
fn ranked(query: &str, listing: &[&str]) -> Vec<String> {
    let bytes: Vec<u8> = listing
        .iter()
        .flat_map(|path| path.bytes().chain([0]))
        .collect();
    let terms: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    rank(&bytes, &terms, FIND_LIMIT)
        .files
        .into_iter()
        .map(|file| file.path)
        .collect()
}

#[test]
fn file_names_rank_before_folders_and_whole_words_before_scattered_letters() {
    assert_eq!(
        ranked(
            "search",
            &[
                "xsxexaxrxcxh.rs",
                "search/other.rs",
                "src/research.rs",
                "src/paletteSearch.ts",
                "src/searching.rs",
                "src/files/search.rs",
                "unrelated.rs",
            ]
        ),
        [
            "src/files/search.rs",
            "src/searching.rs",
            "src/paletteSearch.ts",
            "src/research.rs",
            "search/other.rs",
            "xsxexaxrxcxh.rs",
        ]
    );
}

#[test]
fn terms_match_in_any_order_ignoring_case_and_by_initials() {
    let files = ["web/src/ui/CommandPalette.tsx", "web/src/ui/App.tsx"];
    for query in [
        "palette command",
        "COMMANDP",
        "cp",
        "ui/comm",
        "web palette",
    ] {
        assert_eq!(
            ranked(query, &files).first().map(String::as_str),
            Some(files[0]),
            "{query}"
        );
    }
    assert!(ranked("palette missing", &files).is_empty());
    // Not ASCII: lowercasing İ grows it, so byte offsets must not be mixed.
    assert_eq!(ranked("é i", &["ÉCOLE/İx.txt"]), ["ÉCOLE/İx.txt"]);
}

#[test]
fn equal_matches_list_the_shorter_path_first_and_unusable_names_are_left_out() {
    assert_eq!(
        ranked("mod.rs", &["b/mod.rs", "long/mod.rs", "a/mod.rs"]),
        ["a/mod.rs", "b/mod.rs", "long/mod.rs"]
    );
    // Invalid UTF-8, then a path the byte limit cut short.
    let found = rank(b"a\xff.rs\0whole.rs\0cut.rs", &["rs".to_owned()], 10);
    let paths: Vec<_> = found.files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(paths, ["whole.rs"]);
}

#[tokio::test]
async fn ignored_and_git_files_stay_out_and_hidden_ones_are_asked_for() {
    let root = fixture("find-ignored");
    write(
        &root,
        &[
            ".git/find.rs",
            "node_modules/find.rs",
            ".config/find.rs",
            "src/find.rs",
        ],
    );
    std::fs::write(root.join(".gitignore"), "node_modules/\n").unwrap();
    for (hidden, expected) in [
        (false, vec!["src/find.rs"]),
        (true, vec![".config/find.rs", "src/find.rs"]),
    ] {
        let found = find(&root, "find", hidden, None).await.unwrap();
        let mut paths: Vec<_> = found.files.into_iter().map(|file| file.path).collect();
        paths.sort();
        assert_eq!(paths, expected);
        assert!(!found.truncated);
    }
}

#[tokio::test]
async fn results_and_listings_are_bounded() {
    let root = fixture("find-bounded");
    write(&root, &["one.rs", "two.rs", "three.rs"]);
    let found = find(&root, "rs", false, Some(2)).await.unwrap();
    assert_eq!(found.files.len(), 2);
    assert!(found.truncated);
    let found = find(&root, "rs", false, Some(3)).await.unwrap();
    assert_eq!(found.files.len(), 3);
    assert!(!found.truncated);
    assert!(list(&root, false, 4).await.unwrap().stdout_truncated);
}

#[tokio::test]
async fn empty_folders_find_nothing_and_bad_requests_fail() {
    let root = fixture("find-empty");
    assert!(
        find(&root, "x", false, None)
            .await
            .unwrap()
            .files
            .is_empty()
    );
    find(&root, "  ", false, None).await.unwrap_err();
    let long = "x".repeat(QUERY_LIMIT + 1);
    find(&root, &long, false, None).await.unwrap_err();
    let missing = root.join("missing");
    find(&missing, "x", false, None).await.unwrap_err();
}

#[tokio::test]
async fn typing_pauses_rank_one_shared_listing() {
    let root = fixture("find-cached");
    write(&root, &["first.rs"]);
    let (one, two) = tokio::join!(
        find(&root, "first", false, None),
        find(&root, "fir", false, None)
    );
    assert_eq!(one.unwrap().files.len(), 1);
    assert_eq!(two.unwrap().files.len(), 1);
    // Concurrent requests shared one walk; a later pause reuses it rather than walking again.
    let key = (root.to_path_buf(), false);
    let held = cache().get(&key).cloned().expect("the listing is kept");
    write(&root, &["second.rs"]);
    assert!(
        find(&root, "second", false, None)
            .await
            .unwrap()
            .files
            .is_empty()
    );
    assert!(Arc::ptr_eq(&held, &cache().get(&key).cloned().unwrap()));
    // The other `hidden` setting is its own listing.
    assert_eq!(
        find(&root, "second", true, None).await.unwrap().files.len(),
        1
    );
}

#[tokio::test]
async fn an_expired_listing_is_dropped_and_walked_again() {
    let root = fixture("find-expired");
    write(&root, &["first.rs"]);
    let ttl = Duration::from_millis(50);
    let first = cached_listing(&root, false, ttl).await.unwrap();
    write(&root, &["second.rs"]);
    let key = (root.to_path_buf(), false);
    tokio::time::timeout(Duration::from_secs(60), async {
        while cache().get(&key).is_some() {
            tokio::time::sleep(ttl).await;
        }
    })
    .await
    .expect("an expired listing is dropped");
    let second = cached_listing(&root, false, ttl).await.unwrap();
    assert!(!Arc::ptr_eq(&first, &second));
    assert_eq!(
        find(&root, "second", false, None)
            .await
            .unwrap()
            .files
            .len(),
        1
    );
}

#[tokio::test]
async fn a_failed_listing_is_not_kept() {
    let missing = fixture("find-uncached").join("missing");
    find(&missing, "x", false, None).await.unwrap_err();
    assert!(cache().get(&(missing.clone(), false)).is_none());
    std::fs::create_dir_all(&missing).unwrap();
    write(&missing, &["x.rs"]);
    assert_eq!(
        find(&missing, "x", false, None).await.unwrap().files.len(),
        1
    );
}
