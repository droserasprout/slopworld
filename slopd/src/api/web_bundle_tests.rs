use super::*;

#[test]
fn bundle_paths_reject_encoded_traversal_and_reserved_routes() {
    assert_eq!(asset_name("/").as_deref(), Some("index.html"));
    assert_eq!(
        asset_name("/assets/index.js").as_deref(),
        Some("assets/index.js")
    );
    for path in [
        "/api/health",
        "/ws",
        "/assets/%2e%2e/config.toml",
        "/assets/a%5Cb.js",
        "/assets//app.js",
    ] {
        assert!(asset_name(path).is_none(), "{path}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_dev_bundle_does_not_follow_assets_outside_its_root() {
    let temp = crate::test_support::fixture("web-bundle");
    let bundle = temp.join("bundle");
    std::fs::create_dir_all(bundle.join("assets")).unwrap();
    std::fs::write(bundle.join("index.html"), "bundle").unwrap();
    std::fs::write(temp.join("private"), "private").unwrap();
    std::os::unix::fs::symlink(temp.join("private"), bundle.join("assets/linked")).unwrap();

    assert_eq!(read_asset(&bundle, "index.html").await.unwrap(), b"bundle");
    assert!(read_asset(&bundle, "assets/linked").await.is_none());
}
