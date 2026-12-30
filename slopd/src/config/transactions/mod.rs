//! Configuration transaction coordination, independent of live sessions and transport.
//! Storage owns documents and undo recovery. The runtime adapter owns session validation,
//! atomic authentication publication, and endpoint updates. Callers must retain their
//! operation guards in an owned task during recovery, commit, rollback, and publication.

mod backend;
mod cache;
mod mutation;
pub(crate) mod records;

use crate::config::Config;
use crate::config::validate_config;
use anyhow::{Context, Result, bail};
pub(crate) use mutation::ConfigMutation;
use std::sync::{Arc, Mutex};

/// Runtime effects execute while the transaction's persistence gate remains held.
/// Implementations must publish credentials and their revocation epoch atomically.
/// Endpoint updates remain ordered with persisted commits. Each owner must always use
/// the runtime associated with its accepted records.
pub(crate) trait Runtime: Sync {
    fn snapshot(&self) -> impl std::future::Future<Output = std::sync::Arc<Config>> + Send;
    fn validate(
        &self,
        old: &Config,
        new: &Config,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    fn worktrees(&self) -> crate::worktrees::Store;
    fn publish(&self, change: ConfigChange) -> impl std::future::Future<Output = String> + Send;
    fn update_endpoint(&self, token: &str) -> impl std::future::Future<Output = ()> + Send;
}

pub(crate) struct Transactions {
    pub(crate) records: Arc<records::Records>,
    pub(crate) persist: Arc<tokio::sync::Mutex<()>>,
    pub(crate) library_revision: Mutex<Option<crate::config::catalog::Revision>>,
    /// The last on-disk library revision that failed to load, with its error. A broken
    /// catalog is examined once per change, not once per request or maintenance tick.
    pub(crate) library_rejection: Mutex<Option<LibraryRejection>>,
    #[cfg(test)]
    pub(crate) commit_pause: Mutex<Option<(Arc<tokio::sync::Barrier>, Arc<tokio::sync::Notify>)>>,
    #[cfg(test)]
    pub(crate) recovery_pause: Arc<crate::test_support::Pause>,
}

/// An on-disk library revision that failed to load or validate.
#[derive(Clone, Debug)]
pub(crate) struct LibraryRejection {
    pub(crate) revision: crate::config::catalog::Revision,
    pub(crate) error: String,
}

/// Validated candidate and authentication changes.
pub(crate) struct ConfigChange {
    pub(crate) new: Config,
    pub(crate) root_token_changed: bool,
}

pub(crate) struct PreparedConfigChange {
    change: ConfigChange,
    disk: backend::PreparedDisk,
    worktrees: Option<crate::worktrees::Store>,
    /// The project the user saved explicitly; its cache links are reconciled even when
    /// its record is unchanged. Keyed by id, never by mutation kind: removals share
    /// `ProjectReferences` and must not relink anything.
    relink: Option<String>,
    // Prevent stale candidates, including across a tmux rename before commit.
    _persist: tokio::sync::OwnedMutexGuard<()>,
}

impl PreparedConfigChange {
    /// Commit `files` with this change, in one recovery journal: both land or neither does.
    /// Their owner validated them; the targets' containment is checked again at commit.
    pub(crate) fn with_files(mut self, files: Vec<crate::storage::transaction::Change>) -> Self {
        self.disk.attach_files(files);
        self
    }

    /// Mark `project_id` as explicitly saved so commit reconciles its cache links.
    pub(crate) fn relink(mut self, project_id: &str) -> Self {
        self.relink = Some(project_id.to_owned());
        self
    }
}

pub(crate) enum SettingsEdit {
    Patch(toml::Value),
    Replace(String),
}

/// Whether a settings edit may change the root token.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TokenEdit {
    Allowed,
    Refused,
}

impl Transactions {
    pub(crate) fn new(
        records: Arc<records::Records>,
        library_revision: Option<crate::config::catalog::Revision>,
    ) -> Self {
        Self {
            records,
            library_revision: Mutex::new(library_revision),
            library_rejection: Mutex::new(None),
            persist: Arc::new(tokio::sync::Mutex::new(())),
            #[cfg(test)]
            commit_pause: Mutex::new(None),
            #[cfg(test)]
            recovery_pause: Arc::default(),
        }
    }

    /// Worktree lifecycle callers retain their own session/worktree guards.
    pub(crate) async fn save_worktrees(&self, store: &crate::worktrees::Store) -> Result<()> {
        let gate = self.persist.clone().lock_owned().await;
        self.records
            .save_worktrees(store.worktrees.clone(), &gate)
            .await
    }

    /// The persistence gate, once recovery has finished under it. Preparing callers may be
    /// dropped, which does not stop a file write that has started: recovery keeps the gate in
    /// a task of its own, so its last write cannot land on top of a later commit.
    async fn recovered_gate(&self) -> Result<tokio::sync::OwnedMutexGuard<()>> {
        let persist = self.persist.clone().lock_owned().await;
        let records = self.records.clone();
        #[cfg(test)]
        let pause = self.recovery_pause.clone();
        tokio::spawn(async move {
            #[cfg(test)]
            crate::test_support::pause_at(&pause).await;
            records.recover(&persist).await?;
            Ok(persist)
        })
        .await
        .context("workspace recovery stopped")?
    }

    /// Validate a private snapshot and retain the persistence lock until commit or drop.
    pub(crate) async fn prepare<T>(
        &self,
        runtime: &impl Runtime,
        mutation: ConfigMutation,
        update: impl FnOnce(&mut Config) -> Result<(T, bool)>,
    ) -> Result<(T, Option<PreparedConfigChange>)> {
        let persist = self.recovered_gate().await?;
        let old = runtime.snapshot().await;
        let mut candidate = Config::clone(&old);
        let (result, changed) = update(&mut candidate)?;
        if !changed {
            return Ok((result, None));
        }

        mutation.validate(&old, &candidate)?;
        runtime.validate(&old, &candidate).await?;
        let change = prepare_candidate(&old, candidate)?;
        let disk = self
            .prepare_config_disk(mutation, &old, &change.new)
            .await?;
        Ok((
            result,
            Some(PreparedConfigChange {
                change,
                disk,
                worktrees: None,
                relink: None,
                _persist: persist,
            }),
        ))
    }

    /// Intent is already durable and Git has moved. The record undo baseline is
    /// the relocating state, never a ready record pointing at the old checkout.
    pub(crate) async fn commit_project_relocation(
        &self,
        runtime: &impl Runtime,
        mut prepared: PreparedConfigChange,
        store: &crate::worktrees::Store,
    ) -> Result<()> {
        prepared.disk.attach_worktrees(&store.worktrees)?;
        prepared.worktrees = Some(store.clone());
        self.commit(runtime, prepared).await
    }

    /// Run inside the caller's owned operation, retaining all runtime guards until return.
    pub(crate) async fn commit(
        &self,
        runtime: &impl Runtime,
        prepared: PreparedConfigChange,
    ) -> Result<()> {
        anyhow::ensure!(
            Arc::ptr_eq(
                tokio::sync::OwnedMutexGuard::mutex(&prepared._persist),
                &self.persist
            ),
            "prepared configuration belongs to another transaction owner"
        );
        let PreparedConfigChange {
            change,
            disk,
            worktrees,
            relink,
            _persist,
        } = prepared;
        let old = runtime.snapshot().await;
        let store = match worktrees {
            Some(store) => store,
            None => runtime.worktrees(),
        };
        // Blocking filesystem walk over changed projects only; the owned operation keeps
        // the persistence gate held. Commits that touch no project skip it entirely.
        let links = if cache::links_affected(&old, &change.new, relink.as_deref()) {
            let new = change.new.clone();
            tokio::task::spawn_blocking(move || {
                cache::reconcile_store_links(&store, &old, &new, relink.as_deref())
            })
            .await
            .context("cache link reconciliation stopped")??
        } else {
            cache::LinkChanges::default()
        };
        if let Err(error) = disk.commit(&_persist).await {
            return Err(
                tokio::task::spawn_blocking(move || links.rollback_error(error))
                    .await
                    .unwrap_or_else(|join| {
                        anyhow::anyhow!("restoring cache links stopped: {join}")
                    }),
            );
        }
        #[cfg(test)]
        {
            let pause = self
                .commit_pause
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .take();
            if let Some((committed, release)) = pause {
                committed.wait().await;
                release.notified().await;
            }
        }
        if disk.writes_library() {
            self.mark_saved_library(&change.new).await;
        }
        // A rejected library may validate against the new config; examine it again.
        self.set_library_rejection(None);
        disk.publish();
        // Only a root-token rotation changes the descriptor; skip its read and synced
        // rewrite on ordinary agent, project, library and host-shell commits.
        let root_token_changed = change.root_token_changed;
        let token = runtime.publish(change).await;
        if root_token_changed {
            runtime.update_endpoint(&token).await;
        }
        drop(_persist);
        // The mutation caller owns session reconciliation and announcements.
        Ok(())
    }

    /// Read-request shortcut only; pending recovery always requires the owned reload path.
    /// True when the on-disk revision is the accepted one, or one already rejected.
    pub(crate) fn library_is_current(&self) -> bool {
        let records = &self.records;
        // This is only a read-request shortcut, never publication. A pending
        // undo journal always goes through recovery before revision acceptance.
        if !records
            .binding
            .journal()
            .is_ok_and(|path| matches!(path.try_exists(), Ok(false)))
        {
            return false;
        }
        let Ok(revision) =
            crate::config::catalog::revision(&records.binding.config.join("config.toml"))
        else {
            return false;
        };
        self.library_revision
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            == Some(&revision)
            || self.is_rejected(&revision)
    }

    fn is_rejected(&self, revision: &crate::config::catalog::Revision) -> bool {
        self.library_rejection
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|rejection| &rejection.revision == revision)
    }

    fn set_library_rejection(&self, rejection: Option<LibraryRejection>) {
        *self
            .library_rejection
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = rejection;
    }

    /// Why `revision` of the on-disk library was not accepted, naming the broken file.
    pub(super) fn library_rejection_error(
        &self,
        revision: &crate::config::catalog::Revision,
    ) -> Option<String> {
        self.library_rejection
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .filter(|rejection| &rejection.revision == revision)
            .map(|rejection| rejection.error.clone())
    }

    async fn mark_saved_library(&self, expected: &Config) {
        let anchor = self.records.binding.config.join("config.toml");
        let revision = crate::config::catalog::revision(&anchor).ok();
        let matches = match Config::load_library_for(&anchor).await {
            Ok(mut actual) => {
                let mut expected = expected.library.clone();
                // File discovery orders by path; accepted API insertion order
                // is not an external edit. Names are unique across the catalog.
                actual.sort_by(|a, b| a.name.cmp(&b.name));
                expected.sort_by(|a, b| a.name.cmp(&b.name));
                match (serde_json::to_value(actual), serde_json::to_value(expected)) {
                    (Ok(actual), Ok(expected)) => actual == expected,
                    _ => false,
                }
            }
            Err(_) => false,
        };
        if matches && crate::config::catalog::revision(&anchor).ok() == revision {
            *self
                .library_revision
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = revision;
        }
        // Library edits cannot accept an unseen root document revision.
    }

    pub(crate) async fn reload(&self, runtime: &impl Runtime) -> bool {
        let records = &self.records;
        let gate = self.persist.clone().lock_owned().await;
        // A failed rollback can leave valid-looking but uncommitted catalog files.
        // Recover before sampling revisions, including the unchanged fast path.
        if let Err(error) = records.recover(&gate).await {
            tracing::warn!(
                "workspace recovery failed; keeping accepted library catalog: {error:#}"
            );
            return false;
        }
        let anchor = records.binding.config.join("config.toml");
        let Ok(stamp) = crate::config::catalog::revision(&anchor) else {
            return false;
        };
        if self
            .library_revision
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            == Some(&stamp)
            || self.is_rejected(&stamp)
        {
            return false;
        }
        let old = runtime.snapshot().await;
        let result = async {
            let mut next = Config::clone(&old);
            next.library = Config::load_library_for(&anchor).await?;
            prepare_candidate(&old, next)
        }
        .await;
        let change = match result {
            Ok(change) => change,
            Err(error) => {
                tracing::warn!(
                    "library changed on disk but is invalid, keeping accepted catalog: {error:#}"
                );
                // Remember only a stable revision; a file still being written retries.
                if crate::config::catalog::revision(&anchor).ok().as_ref() == Some(&stamp) {
                    self.set_library_rejection(Some(LibraryRejection {
                        revision: stamp,
                        error: format!("{error:#}"),
                    }));
                }
                return false;
            }
        };
        if crate::config::catalog::revision(&anchor).ok().as_ref() != Some(&stamp) {
            return false;
        }
        runtime.publish(change).await;
        *self
            .library_revision
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(stamp);
        self.set_library_rejection(None);
        drop(gate);
        true
    }
    /// Settings never accept workspace membership or an unrelated library revision.
    pub(crate) async fn edit_settings(
        &self,
        runtime: &impl Runtime,
        edit: SettingsEdit,
        token: TokenEdit,
    ) -> Result<()> {
        let gate = self.persist.clone().lock_owned().await;
        let records = &self.records;
        records.recover(&gate).await?;
        let old = runtime.snapshot().await;
        let prepared = match edit {
            SettingsEdit::Patch(patch) => {
                let current = tokio::fs::read_to_string(&records.binding.settings).await?;
                crate::config::settings::document::patch(&old, &current, patch)?
            }
            SettingsEdit::Replace(text) => {
                // Only a waiting token is read from it; a replacement may also repair a file
                // that is missing or unreadable.
                let current = tokio::fs::read_to_string(&records.binding.settings)
                    .await
                    .unwrap_or_default();
                crate::config::settings::document::replace(&old, &current, &text)?
            }
        };
        runtime.validate(&old, &prepared.candidate).await?;
        let change = prepare_candidate(&old, prepared.candidate)?;
        anyhow::ensure!(
            token == TokenEdit::Allowed || !change.root_token_changed,
            "Only the user can change the root token."
        );
        crate::storage::transaction::commit_in_operation(
            &records.binding,
            vec![crate::storage::transaction::Change {
                target: crate::storage::target::Target::Settings,
                mutation: crate::storage::transaction::Mutation::Replace(prepared.text),
            }],
            &gate,
        )
        .await?;
        let token = runtime.publish(change).await;
        runtime.update_endpoint(&token).await;
        Ok(())
    }
}

fn prepare_candidate(old: &Config, mut new: Config) -> Result<ConfigChange> {
    if new.daemon.token == crate::config::TOKEN_REDACTED {
        new.daemon.token.clone_from(&old.daemon.token);
    }
    let root_token_changed = old.daemon.token != new.daemon.token;
    validate_config(&new)?;
    crate::config::check_default_presets(Some(old), &new)?;
    Ok(ConfigChange {
        new,
        root_token_changed,
    })
}

#[cfg(test)]
mod tests;
