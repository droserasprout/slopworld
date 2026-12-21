//! Journal targets and containment. Paths come from the current resolver, never
//! from a journal's binding metadata. Record owners retain identity/name policy.

use std::path::{Component, Path, PathBuf};

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

use crate::paths::normalize;

/// Equality compares normalized current locations. Serialized paths are evidence
/// of the original mapping, not permission to select recovery destinations.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StorageBinding {
    pub(crate) config: PathBuf,
    pub(crate) data: PathBuf,
    pub(crate) settings: PathBuf,
}

impl StorageBinding {
    pub(crate) fn resolved(settings: &Path) -> Result<Self> {
        Self::new(
            &crate::paths::config_root(),
            &crate::paths::data_root(),
            settings,
        )
    }

    pub(crate) fn new(config: &Path, data: &Path, settings: &Path) -> Result<Self> {
        Ok(Self {
            config: normalize(config)?,
            data: normalize(data)?,
            settings: normalize(settings)?,
        })
    }

    pub(crate) fn journal(&self) -> Result<PathBuf> {
        let path = self.data.join("workspace.save-journal");
        ensure!(
            normalize(&path)? == path,
            "workspace journal aliases another path"
        );
        Ok(path)
    }
}

/// Which journal stage resolves a target. A commit writes only stores the daemon still
/// has. Undo recovery also restores records of a retired store
/// ([`crate::config::catalog::RETIRED_TIMERS_DIR`]): a journal an older daemon left
/// mid-rename must not stop startup before that store's warnings run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Purpose {
    Commit,
    Recovery,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "root", content = "path", rename_all = "snake_case")]
pub(crate) enum Target {
    Settings,
    Config(PathBuf),
    Data(PathBuf),
}

impl Target {
    /// The path a commit may write.
    pub(crate) fn resolve(&self, binding: &StorageBinding) -> Result<PathBuf> {
        self.resolve_for(binding, Purpose::Commit)
    }

    pub(crate) fn resolve_for(
        &self,
        binding: &StorageBinding,
        purpose: Purpose,
    ) -> Result<PathBuf> {
        let (root, relative): (&Path, &Path) = match self {
            Self::Settings => return Ok(binding.settings.clone()),
            Self::Config(path) => (&binding.config, path),
            Self::Data(path) => (&binding.data, path),
        };
        ensure!(
            relative
                .components()
                .all(|part| matches!(part, Component::Normal(_))),
            "invalid storage target {}",
            relative.display()
        );
        let parts: Vec<_> = relative.iter().map(|part| part.to_str()).collect();
        ensure!(
            self.allowed(&parts, purpose),
            "unsupported storage target {}",
            relative.display()
        );
        let path = root.join(relative);
        // A symlink within a store is not authority to access another store or a
        // sibling record. Require the canonical spelling to match the exact target.
        ensure!(
            normalize(&path)? == path,
            "storage target aliases another path: {}",
            path.display()
        );
        Ok(path)
    }

    fn allowed(&self, parts: &[Option<&str>], purpose: Purpose) -> bool {
        match (self, parts) {
            (Self::Config(_), [Some("projects"), Some(name)]) => opaque_file(name),
            (Self::Config(_), [Some(crate::config::catalog::RETIRED_TIMERS_DIR), Some(name)]) => {
                purpose == Purpose::Recovery && catalog_file(name)
            }
            (Self::Config(_), [Some(directory), Some(name)])
                if crate::config::LibraryItemKind::from_config_dir(directory).is_some() =>
            {
                catalog_file(name)
            }
            // Flow files (`flows::library`): `flows/<project-id>/<name>.star`.
            (Self::Config(_), [Some("flows"), Some(project), Some(name)]) => {
                crate::storage_id::valid(project) && flow_file(name)
            }
            (Self::Data(_), [Some("agents" | "host_shells" | "worktrees"), Some(name)]) => {
                opaque_file(name)
            }
            (Self::Data(_), [Some("tasks"), Some(name)]) => name
                .strip_suffix(".toml")
                .is_some_and(crate::storage_id::valid),
            (Self::Data(_), [Some("credentials.toml")]) => true,
            _ => false,
        }
    }
}

fn opaque_file(name: &str) -> bool {
    name.strip_suffix(".toml")
        .is_some_and(crate::storage_id::valid)
}

/// `<name>.star` with a flow name, or `<name>_test.star`.
fn flow_file(name: &str) -> bool {
    name.strip_suffix(".star").is_some_and(|stem| {
        crate::config::valid_flow_name(stem.strip_suffix("_test").unwrap_or(stem))
    })
}

fn catalog_file(name: &str) -> bool {
    name.strip_suffix(".toml").is_some_and(|stem| {
        !stem.trim().is_empty()
            && stem != "."
            && stem != ".."
            && !stem.chars().any(char::is_control)
            && !stem.contains('\\')
    })
}
