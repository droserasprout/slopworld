use super::*;

#[test]
fn query_flags_accept_shell_words_and_reject_typos() {
    let browse: BrowseReq =
        serde_json::from_str(r#"{"files":"yes","hidden":"off","limit":12}"#).unwrap();
    assert!(browse.files);
    assert!(!browse.hidden);
    assert_eq!(browse.limit, Some(12));

    let search: SearchReq = serde_json::from_str(
        r#"{"gitignore":"1","regex":"on","case":"0","word":"no","hidden":"true"}"#,
    )
    .unwrap();
    assert!(search.gitignore && search.regex && search.hidden);
    assert!(!search.case && !search.word);

    for (counts, expected) in [("0", false), ("false", false), ("yes", true)] {
        let git: GitReq =
            serde_json::from_value(serde_json::json!({ "path": "/r", "counts": counts })).unwrap();
        assert_eq!(git.counts, Some(expected), "{counts}");
    }
    let git: GitReq = serde_json::from_str(r#"{"path":"/r"}"#).unwrap();
    assert_eq!(git.counts, None);

    let error = serde_json::from_str::<BrowseReq>(r#"{"files":"sometimes"}"#)
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("expected a yes or a no"), "{error}");
}
