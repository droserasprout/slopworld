use super::*;

#[test]
fn home_relative_roots_and_explicit_paths_expand_before_consumption() {
    let lookup = |key: &str| match key {
        "HOME" => Some(OsString::from("/home/test")),
        "SLOPD_CONFIG_ROOT" => Some(OsString::from("~/config")),
        "SLOPD_DATA" => Some(OsString::from("~/data")),
        "SLOPD_CACHE" => Some(OsString::from("~/cache")),
        _ => None,
    };
    assert_eq!(
        Root::Config.resolve_with(lookup),
        PathBuf::from("/home/test/config")
    );
    assert_eq!(
        Root::Data.resolve_with(lookup),
        PathBuf::from("/home/test/data")
    );
    assert_eq!(
        Root::Cache.resolve_with(lookup),
        PathBuf::from("/home/test/cache")
    );
    for mode in [Mode::Native, Mode::Sidecar] {
        let config = mode.config_dir_with(lookup);
        assert_eq!(
            mode.endpoint_path_with(lookup),
            config.join("endpoints/local.toml")
        );
        let explicit = |key| match key {
            "SLOPD_ENDPOINT" => Some(OsString::from("~/endpoint.toml")),
            _ => lookup(key),
        };
        assert_eq!(
            mode.endpoint_path_with(explicit),
            PathBuf::from("/home/test/endpoint.toml")
        );
    }
    assert_eq!(
        expand_home(PathBuf::from("relative/path"), lookup),
        PathBuf::from("relative/path")
    );
    assert_eq!(
        expand_home(PathBuf::from("~someone/path"), lookup),
        PathBuf::from("~someone/path")
    );
}

#[test]
fn roots_are_independent_and_endpoint_override_wins() {
    let lookup = |key: &str| match key {
        "SLOPD_CONFIG_ROOT" => Some(OsString::from("/chosen/config")),
        "SLOPD_DATA" => Some(OsString::from("/chosen/data")),
        "SLOPD_CACHE" => Some(OsString::from("/chosen/cache")),
        _ => None,
    };
    assert_eq!(
        Root::Config.resolve_with(lookup),
        PathBuf::from("/chosen/config")
    );
    assert_eq!(
        Root::Data.resolve_with(lookup),
        PathBuf::from("/chosen/data")
    );
    assert_eq!(
        Root::Cache.resolve_with(lookup),
        PathBuf::from("/chosen/cache")
    );
    assert_eq!(
        Mode::Native.endpoint_path_with(lookup),
        PathBuf::from("/chosen/config/endpoints/local.toml")
    );
    assert_eq!(
        Mode::Native.endpoint_path_with(|key| {
            if key == "SLOPD_ENDPOINT" {
                Some(OsString::from("/explicit/endpoint.toml"))
            } else {
                lookup(key)
            }
        }),
        PathBuf::from("/explicit/endpoint.toml")
    );
}

#[test]
fn sidecar_paths_use_separate_subdirectories_and_the_endpoint_override() {
    let lookup = |key: &str| match key {
        "SLOPD_CONFIG_ROOT" => Some(OsString::from("/config")),
        "SLOPD_DATA" => Some(OsString::from("/data")),
        "SLOPD_CACHE" => Some(OsString::from("/cache")),
        _ => None,
    };
    assert_eq!(
        Mode::Sidecar.config_dir_with(lookup),
        PathBuf::from("/config/sidecar")
    );
    assert_eq!(
        Mode::Sidecar.daemon_data_dir_with(lookup),
        PathBuf::from("/data/sidecar/daemon")
    );
    assert_eq!(
        Mode::Sidecar.endpoint_path_with(lookup),
        PathBuf::from("/config/sidecar/endpoints/local.toml")
    );
    let explicit = |key: &str| match key {
        "SLOPD_ENDPOINT" => Some(OsString::from("/explicit/endpoint.toml")),
        _ => lookup(key),
    };
    for mode in [Mode::Native, Mode::Sidecar] {
        assert_eq!(
            mode.endpoint_path_with(explicit),
            PathBuf::from("/explicit/endpoint.toml")
        );
    }
}
