//! Application roots and mode-specific host paths shared by the daemon, CLIs and desktop shell.
//! Container mount targets stay fixed; docker/compose.yaml maps these host paths into them.

use std::ffi::OsString;
use std::path::PathBuf;

pub(crate) enum Root {
    Config,
    Data,
    Cache,
}

impl Root {
    pub(crate) fn resolve(self) -> PathBuf {
        self.resolve_with(std::env::var_os)
    }

    pub(crate) fn resolve_with(self, lookup: impl Fn(&'static str) -> Option<OsString>) -> PathBuf {
        let (variable, xdg, default) = match self {
            Self::Config => ("SLOPD_CONFIG_ROOT", "XDG_CONFIG_HOME", ".config"),
            Self::Data => ("SLOPD_DATA", "XDG_DATA_HOME", ".local/share"),
            Self::Cache => ("SLOPD_CACHE", "XDG_CACHE_HOME", ".cache"),
        };
        if let Some(path) = lookup(variable) {
            return expand_home(PathBuf::from(path), &lookup);
        }
        let home = lookup("HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(std::env::home_dir);
        let base = lookup(xdg)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| home.map(|home| home.join(default)));
        base.unwrap_or_else(|| PathBuf::from(".")).join("slopworld")
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    #[default]
    Native,
    Sidecar,
}

impl Mode {
    pub(crate) fn config_dir(self) -> PathBuf {
        self.config_dir_with(std::env::var_os)
    }

    pub(crate) fn config_dir_with(
        self,
        lookup: impl Fn(&'static str) -> Option<OsString>,
    ) -> PathBuf {
        let root = Root::Config.resolve_with(lookup);
        match self {
            Self::Native => root,
            Self::Sidecar => root.join("sidecar"),
        }
    }

    pub(crate) fn daemon_data_dir(self) -> PathBuf {
        self.daemon_data_dir_with(std::env::var_os)
    }

    pub(crate) fn daemon_data_dir_with(
        self,
        lookup: impl Fn(&'static str) -> Option<OsString>,
    ) -> PathBuf {
        let root = Root::Data.resolve_with(lookup);
        match self {
            Self::Native => root,
            Self::Sidecar => root.join("sidecar/daemon"),
        }
    }

    pub(crate) fn endpoint_path(self) -> PathBuf {
        self.endpoint_path_with(std::env::var_os)
    }

    pub(crate) fn endpoint_path_with(
        self,
        lookup: impl Fn(&'static str) -> Option<OsString>,
    ) -> PathBuf {
        lookup("SLOPD_ENDPOINT")
            .map(|path| expand_home(PathBuf::from(path), &lookup))
            .unwrap_or_else(|| self.config_dir_with(lookup).join("endpoints/local.toml"))
    }

    /// Named connections override the environment without changing process-global state.
    pub(crate) fn endpoint_path_for(self, name: Option<&str>) -> Result<PathBuf, String> {
        match name {
            Some(name) => {
                validate_endpoint_name(name)?;
                Ok(self
                    .config_dir()
                    .join("endpoints")
                    .join(format!("{name}.toml")))
            }
            None => Ok(self.endpoint_path()),
        }
    }

    /// Read-only path queries let recipes consume this policy without reproducing it.
    pub(crate) fn query(self, name: &str, endpoint: Option<&str>) -> Result<PathBuf, String> {
        let path = match name {
            "config" => self.config_dir(),
            "data" => self.daemon_data_dir(),
            "cache" => match self {
                Self::Native => Root::Cache.resolve(),
                Self::Sidecar => Root::Cache.resolve().join("sidecar"),
            },
            "endpoint" => self.endpoint_path_for(endpoint)?,
            _ => {
                return Err(format!(
                    "unknown path {name:?}; use config, data, cache, or endpoint"
                ));
            }
        };
        std::path::absolute(&path).map_err(|error| format!("resolving {}: {error}", path.display()))
    }
}

/// Expand home-relative overrides before handing paths to any consumer.
/// Other relative paths retain their interpretation against the caller's cwd.
pub(crate) fn expand_home(
    path: PathBuf,
    lookup: impl Fn(&'static str) -> Option<OsString>,
) -> PathBuf {
    let Ok(suffix) = path.strip_prefix("~") else {
        return path;
    };
    lookup("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .or_else(std::env::home_dir)
        .map(|home| home.join(suffix))
        .unwrap_or(path)
}

#[cfg(test)]
#[path = "application_paths_tests.rs"]
mod tests;

/// Keep names portable and confined to one file beneath endpoints/.
pub(crate) fn validate_endpoint_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err("endpoint name must contain only letters, digits, '-' or '_'".into());
    }
    Ok(())
}
