//! Configuration edits, catalog reload and publication coordination.
//! Transactions own persistence; sessions retain live validation, invalidation and leases.
use super::{Application, LibraryMutation, LibraryRuntime};
use crate::config::transactions::{ConfigMutation, PreparedConfigChange, SettingsEdit};
use crate::config::{Config, patch::json_to_toml};
use anyhow::Result;
use serde_json::Value;

#[derive(Clone)]
pub(crate) struct Configuration {
    app: Application,
}
impl Configuration {
    pub(crate) fn new(application: &Application) -> Self {
        Self {
            app: application.clone(),
        }
    }
}
impl Configuration {
    fn runtime(&self) -> super::config_runtime::ConfigRuntime {
        super::config_runtime::ConfigRuntime::new(
            self.app.sessions.clone(),
            self.app.workspace.clone(),
            self.app.config_authority.clone(),
        )
    }
    pub(crate) async fn config(&self) -> std::sync::Arc<Config> {
        self.app.config_authority.snapshot().await
    }
    pub(crate) async fn update_cfg<T>(
        &self,
        mutation: ConfigMutation,
        update: impl FnOnce(&mut Config) -> Result<T>,
    ) -> Result<T> {
        self.update_cfg_if_changed(mutation, |cfg| update(cfg).map(|result| (result, true)))
            .await
    }
    pub(crate) async fn update_cfg_if_changed<T>(
        &self,
        mutation: ConfigMutation,
        update: impl FnOnce(&mut Config) -> Result<(T, bool)>,
    ) -> Result<T> {
        self.app
            .sessions
            .session_operation(async {
                let (result, prepared) = self.prepare_cfg_change(mutation, update).await?;
                if let Some(prepared) = prepared {
                    self.commit_prepared_cfg(prepared).await?;
                }
                Ok(result)
            })
            .await
    }
    /// Like [`Self::update_cfg`], committing `files` in the same recovery journal as the
    /// records `update` changes: both land or neither does. The commit runs even when the
    /// records are unchanged, for the files.
    pub(crate) async fn update_cfg_with_files<T>(
        &self,
        mutation: ConfigMutation,
        update: impl FnOnce(&mut Config) -> Result<T>,
        files: Vec<crate::storage::transaction::Change>,
    ) -> Result<T> {
        self.app
            .sessions
            .session_operation(async {
                let (result, prepared) = self
                    .prepare_cfg_change(mutation, |cfg| update(cfg).map(|result| (result, true)))
                    .await?;
                let prepared = prepared
                    .ok_or_else(|| anyhow::anyhow!("a configuration change was not prepared"))?;
                self.commit_prepared_cfg(prepared.with_files(files)).await?;
                Ok(result)
            })
            .await
    }
    pub(crate) async fn prepare_cfg_change<T>(
        &self,
        mutation: ConfigMutation,
        update: impl FnOnce(&mut Config) -> Result<(T, bool)>,
    ) -> Result<(T, Option<PreparedConfigChange>)> {
        self.app
            .workspace
            .configuration
            .prepare(&self.runtime(), mutation, update)
            .await
    }
    pub(crate) async fn commit_prepared_cfg(&self, prepared: PreparedConfigChange) -> Result<()> {
        let manager = self.clone();
        self.app
            .sessions
            .owned_session_operation(Box::pin(async move {
                manager
                    .app
                    .workspace
                    .configuration
                    .commit(&manager.runtime(), prepared)
                    .await?;
                Ok(())
            }))
            .await
    }
    pub(crate) async fn commit_project_relocation(
        &self,
        prepared: PreparedConfigChange,
        store: &crate::worktrees::Store,
    ) -> Result<()> {
        let manager = self.clone();
        let store = store.clone();
        self.app
            .sessions
            .owned_session_operation(Box::pin(async move {
                manager
                    .app
                    .workspace
                    .configuration
                    .commit_project_relocation(&manager.runtime(), prepared, &store)
                    .await
            }))
            .await
    }
    pub(crate) async fn patch_config(&self, patch: Value) -> Result<()> {
        self.edit_record_settings(SettingsEdit::Patch(json_to_toml(patch)?))
            .await
    }
    pub(crate) async fn replace_config(&self, text: &str) -> Result<()> {
        self.edit_record_settings(SettingsEdit::Replace(text.to_owned()))
            .await
    }
    async fn edit_record_settings(&self, edit: SettingsEdit) -> Result<()> {
        let manager = self.clone();
        self.app
            .sessions
            .owned_session_operation(async move {
                manager
                    .app
                    .workspace
                    .configuration
                    .edit_settings(&manager.runtime(), edit)
                    .await?;
                manager.finish_config_change().await;
                Ok(())
            })
            .await
    }
    pub(crate) async fn reload_if_changed(&self) -> bool {
        // A shared WebSocket operation also blocks a reload; the next admission reloads.
        if self.app.sessions.session_request_active()
            || self.app.sessions.session_read_operation_active()
        {
            return false;
        }
        // Nothing to accept: do not queue an exclusive waiter, which the fair boundary
        // puts ahead of every later read. Maintenance asks every two seconds.
        if self.app.workspace.configuration.library_is_current() {
            return false;
        }
        let manager = self.clone();
        // A request waiting for this reload sees it as its `reload` phase.
        let reload = self.app.sessions.owned_session_operation(async move {
            if !manager
                .app
                .workspace
                .configuration
                .reload(&manager.runtime())
                .await
            {
                return false;
            }
            manager
                .app
                .services
                .announce_library(&*manager.config().await)
                .await;
            true
        });
        crate::request_timing::measure(crate::request_timing::Phase::Reload, reload).await
    }
    pub(crate) async fn reload_if_stale(&self) {
        self.reload_if_changed().await;
    }
    /// Reconcile only after releasing the persistence gate, then publish accepted views.
    async fn finish_config_change(&self) {
        self.app
            .services
            .music
            .configure_output(self.config().await.daemon.audio_output.clone());
        self.app.sessions.sync_from_config().await;
        super::projects::publish(&self.app).await;
        self.app
            .services
            .announce_library(&*self.config().await)
            .await;
    }
}

impl LibraryRuntime for Configuration {
    async fn reload(&self) {
        self.reload_if_changed().await;
    }
    async fn config(&self) -> std::sync::Arc<Config> {
        Configuration::config(self).await
    }
    async fn commit(&self, mutation: LibraryMutation) -> Result<()> {
        self.update_cfg(ConfigMutation::Library, |cfg| mutation.apply(cfg))
            .await
    }
    async fn announce_projects(&self) {
        super::projects::publish(&self.app).await;
    }
}

impl Configuration {
    /// Reload under the exclusive identity guard before authorization.
    pub(crate) async fn session_request<F: std::future::Future>(&self, request: F) -> F::Output {
        self.app
            .sessions
            .session_operation(async {
                self.reload_if_changed().await;
                self.app.sessions.admitted_request(request).await
            })
            .await
    }

    /// Read admission refreshes configuration before acquiring the shared identity guard.
    pub(crate) async fn session_read_request<F: std::future::Future>(
        &self,
        request: F,
    ) -> F::Output {
        self.reload_if_stale().await;
        self.app
            .sessions
            .session_read_operation(self.app.sessions.admitted_request(request))
            .await
    }
}

#[cfg(test)]
#[path = "configuration_tests.rs"]
mod tests;

impl Configuration {
    pub(crate) async fn remove_agent_record(&self, name: &str) -> Result<()> {
        self.update_cfg(ConfigMutation::Agents, |cfg| {
            cfg.sessions.retain(|session| session.name != name);
            Ok(())
        })
        .await
    }
}
