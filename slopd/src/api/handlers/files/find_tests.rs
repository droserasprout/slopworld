use super::*;

fn request(path: String, q: &str) -> Query<FindFilesReq> {
    Query(FindFilesReq {
        path,
        q: q.into(),
        hidden: false,
        limit: None,
    })
}

#[tokio::test]
async fn find_files_replies_with_ranked_relative_paths_or_a_bad_request() {
    let fixture = crate::api::handlers::tests::fixture("find-files");
    std::fs::create_dir(fixture.join("src")).unwrap();
    std::fs::write(fixture.join("src/needle.rs"), "").unwrap();
    std::fs::write(fixture.join("other.rs"), "").unwrap();
    let app = crate::application::test_application(crate::config::Config::default());
    let root = fixture.to_str().unwrap().to_owned();

    let found = find_files(State(app.clone()), request(root.clone(), "needle"))
        .await
        .unwrap()
        .0;
    assert_eq!(found.path, root);
    assert_eq!(found.files.len(), 1);
    assert_eq!(found.files[0].path, "src/needle.rs");
    assert!(!found.truncated);

    for (path, q) in [
        (String::new(), "needle"),
        (root.clone(), " "),
        (format!("{root}/missing"), "needle"),
    ] {
        let (status, _) = find_files(State(app.clone()), request(path, q))
            .await
            .unwrap_err();
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
}
