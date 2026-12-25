//! Agent/host-shell document schema and extension preservation. Runtime-only
//! fields are discarded on write. One nested schema governs decode and retention.

use super::document::{preserve, retain_known};
use crate::config::{AgentPermissions, SessionCfg};
use anyhow::{Context, Result};

pub(super) const HOST: &[&str] = &[
    "storage_order",
    "id",
    "name",
    "label",
    "project",
    "path",
    "autostart",
];
pub(super) const AGENT: &[&str] = &[
    "storage_order",
    "worktree",
    "name",
    "label",
    "state_id",
    "project",
    "command",
    "cmd",
    "args",
    "sandbox",
    "allow",
    "profile",
    "persistent_tmp",
    "network",
    "dns",
    "limits",
    "autostart",
    "auto_resume",
    "initial_prompt",
    // Also read by the upgrade only.
    "workers",
    "permissions",
    "parent_id",
    "worker",
    "parent",
    "task_id",
    "intent",
    "reader_label",
    "reader_path",
    "reader_key",
    "reader_scope",
    "reader_pinned",
    "reader_line",
    "worker_token",
    "daemon_token",
];
const LIMITS: &[&str] = &["memory_mb", "pids", "nofile", "cpu_pct"];
const DNS: &[&str] = &["mode", "servers"];
const PERMISSIONS: &[&str] = &[
    "followup",
    "cancel",
    "terminal",
    "lifecycle",
    "delete",
    "board_access",
    "boards",
    "spawn",
    // Read by `AgentPermissions::upgrade_record`, and left out of the next write.
    "own_project_board",
    "visible_boards",
    "worktrees",
    "land",
    "flows",
];

// Field metadata stays explicit because disk extension lifetimes are not part of
// the API model. Tests compare every known-key set to Serde's complete field list,
// including optional fields omitted from default serialization.
struct NestedField {
    name: &'static str,
    known: &'static [&'static str],
    shape: ExtensionShape,
}

#[derive(Clone, Copy)]
enum ExtensionShape {
    Table,
    // Clearing the last modeled limit keeps an extension-only table.
    RetainedTable,
}

const NESTED_FIELDS: &[NestedField] = &[
    NestedField {
        name: "permissions",
        known: PERMISSIONS,
        shape: ExtensionShape::Table,
    },
    NestedField {
        name: "limits",
        known: LIMITS,
        shape: ExtensionShape::RetainedTable,
    },
    NestedField {
        name: "dns",
        known: DNS,
        shape: ExtensionShape::Table,
    },
];

impl NestedField {
    fn retain_modeled(&self, document: &mut toml::Value) {
        let Some(value) = document.get_mut(self.name) else {
            return;
        };
        retain_known(value, self.known);
    }

    fn preserve_extensions(
        &self,
        document: &mut toml::Value,
        old: Option<&toml::Value>,
    ) -> Result<()> {
        let previous = old.and_then(|old| old.get(self.name));
        if let Some(next) = document.get_mut(self.name) {
            preserve(next, previous, self.known);
        } else if matches!(self.shape, ExtensionShape::RetainedTable) {
            let mut extensions = toml::Value::Table(Default::default());
            preserve(&mut extensions, previous, self.known);
            if extensions.as_table().is_some_and(|table| !table.is_empty()) {
                document
                    .as_table_mut()
                    .context("serialized definition is not a table")?
                    .insert(self.name.into(), extensions);
            }
        }
        Ok(())
    }
}

pub(super) fn decode(raw: &toml::Value) -> Result<SessionCfg> {
    let mut modeled = raw.clone();
    // API schemas reject unknown nested policy fields. Disk records retain
    // them as extensions without interpreting them as current policy.
    for field in NESTED_FIELDS {
        field.retain_modeled(&mut modeled);
    }
    let mut record = serde_json::to_value(modeled)?;
    AgentPermissions::upgrade_record(&mut record);
    Ok(serde_json::from_value(record)?)
}

pub(super) fn prepare(
    value: &SessionCfg,
    order: i64,
    old: Option<&toml::Value>,
) -> Result<toml::Value> {
    let mut new = super::document::prepare(value, order, old, AGENT)?;
    for field in NESTED_FIELDS {
        field.preserve_extensions(&mut new, old)?;
    }
    Ok(new)
}

#[cfg(test)]
#[path = "session_document_tests.rs"]
mod tests;
