//! Project and checkout schemas and retained extensions. Mount extensions follow
//! their destination, which is the unique ownership key of a project mount.
use super::{
    document::{prepare, preserve_rows, retain_known},
    target::{StorageBinding, Target},
    workspace::{project_target, worktree_target},
};
use crate::{
    config::ProjectCfg,
    worktrees::{Worktree, WorktreePhase},
};
use anyhow::{Result, ensure};
use serde::{Serialize, de::DeserializeOwned};
use std::{collections::HashSet, path::PathBuf};

pub(crate) trait Record: Clone + Serialize + DeserializeOwned {
    fn id(&self) -> &str;
    fn directory(binding: &StorageBinding) -> PathBuf;
    fn target(id: &str) -> Target;
    fn fields() -> &'static [&'static str];
    fn validate(&self) -> Result<()>;
    fn validate_collection(values: &[Self]) -> Result<()>;
    fn decode(raw: &toml::Value) -> Result<Self> {
        Ok(raw.clone().try_into()?)
    }
    fn document(&self, order: i64, old: Option<&toml::Value>) -> Result<toml::Value> {
        prepare(self, order, old, Self::fields())
    }
}

impl Record for ProjectCfg {
    fn id(&self) -> &str {
        &self.id
    }
    fn directory(binding: &StorageBinding) -> PathBuf {
        binding.config.join("projects")
    }
    fn target(id: &str) -> Target {
        project_target(id)
    }
    fn fields() -> &'static [&'static str] {
        &[
            "storage_order",
            "id",
            "name",
            "dir",
            "temp",
            "worktree_root",
            "mounts",
            "checks",
            "land",
            "finish_gate",
            "flows",
            "flow_approval",
        ]
    }
    fn validate(&self) -> Result<()> {
        ensure!(
            crate::storage_id::valid(&self.id),
            "invalid project identity"
        );
        crate::config::validate_project_names(std::slice::from_ref(self))?;
        crate::config::validate_mount_paths(self)
    }
    fn validate_collection(values: &[Self]) -> Result<()> {
        crate::config::validate_project_names(values)
    }
    fn decode(raw: &toml::Value) -> Result<Self> {
        let mut modeled = raw.clone();
        if let Some(mounts) = modeled
            .get_mut("mounts")
            .and_then(toml::Value::as_array_mut)
        {
            for mount in mounts {
                retain_known(mount, &["from", "to", "mode"]);
            }
        }
        Ok(modeled.try_into()?)
    }
    fn document(&self, order: i64, old: Option<&toml::Value>) -> Result<toml::Value> {
        let mut next = prepare(self, order, old, Self::fields())?;
        preserve_rows(&mut next, old, "mounts", "to", &["from", "to", "mode"]);
        Ok(next)
    }
}

impl Record for Worktree {
    fn id(&self) -> &str {
        &self.id
    }
    fn directory(binding: &StorageBinding) -> PathBuf {
        binding.data.join("worktrees")
    }
    fn target(id: &str) -> Target {
        worktree_target(id)
    }
    fn fields() -> &'static [&'static str] {
        &[
            "storage_order",
            "id",
            "project_id",
            "name",
            "path",
            "repository",
            "managed",
            "initial_branch",
            "base",
            "phase",
            "error",
            "relocation",
            "landed",
        ]
    }
    fn validate(&self) -> Result<()> {
        ensure!(
            crate::storage_id::valid(&self.id),
            "invalid worktree identity (Main is derived)"
        );
        ensure!(
            crate::storage_id::valid(&self.project_id),
            "invalid worktree project identity"
        );
        crate::config::project_name_component(&self.name)?;
        ensure!(
            std::path::Path::new(&self.path).is_absolute()
                && std::path::Path::new(&self.repository).is_absolute(),
            "worktree paths must be absolute"
        );
        ensure!(
            self.phase != WorktreePhase::Relocating || self.relocation.is_some(),
            "relocating worktree requires structured relocation intent"
        );
        if let Some(intent) = &self.relocation {
            ensure!(
                self.phase == WorktreePhase::Relocating,
                "relocation intent requires relocating phase"
            );
            ensure!(
                intent.source == self.path
                    && std::path::Path::new(&intent.destination).is_absolute()
                    && intent.source != intent.destination,
                "invalid worktree relocation paths"
            );
        }
        Ok(())
    }
    fn document(&self, order: i64, old: Option<&toml::Value>) -> Result<toml::Value> {
        let mut next = prepare(self, order, old, Self::fields())?;
        if let Some(intent) = next.get_mut("relocation") {
            super::document::preserve(
                intent,
                old.and_then(|old| old.get("relocation")),
                &["source", "destination"],
            );
        }
        if let Some(landed) = next.get_mut("landed") {
            super::document::preserve(
                landed,
                old.and_then(|old| old.get("landed")),
                &["target", "tip"],
            );
        }
        Ok(next)
    }
    fn validate_collection(values: &[Self]) -> Result<()> {
        let mut paths = HashSet::new();
        for value in values {
            ensure!(paths.insert(&value.path), "duplicate checkout path");
        }
        Ok(())
    }
}
