//! Library catalog mutation policy and publication.
//! Session adapters retain configuration transaction and authorization guards.
use super::{Event, Services};
use crate::config::transactions::{ConfigMutation, PreparedConfigChange};
use crate::config::{Config, LibraryItemCfg, check_library_item};
use anyhow::{Result, anyhow, bail};

#[derive(Clone)]
pub(crate) struct Library {
    app: super::Application,
}

impl Library {
    pub(crate) fn new(application: &super::Application) -> Self {
        Self {
            app: application.clone(),
        }
    }

    fn configuration(&self) -> super::Configuration {
        super::Configuration::new(&self.app)
    }

    async fn mutate_library(&self, mutation: LibraryMutation) -> Result<()> {
        let configuration = self.configuration();
        configuration.reload_if_changed().await;
        let replaced = matches!(mutation, LibraryMutation::Replace { .. });
        configuration
            .update_cfg(ConfigMutation::Library, |cfg| mutation.apply(cfg))
            .await?;
        if replaced {
            super::projects::publish(&self.app).await;
        }
        self.app
            .services
            .announce_library(&*configuration.config().await)
            .await;
        Ok(())
    }

    pub(crate) async fn library(&self) -> Vec<LibraryItemCfg> {
        self.configuration().config().await.library.clone()
    }

    pub(crate) async fn add_library_item(&self, item: LibraryItemCfg) -> Result<()> {
        self.mutate_library(LibraryMutation::Add(item)).await
    }

    pub(crate) async fn update_library_item(&self, name: &str, item: LibraryItemCfg) -> Result<()> {
        self.mutate_library(LibraryMutation::Replace {
            name: name.into(),
            item,
        })
        .await
    }

    /// Items name the agent template they run with, so they follow its rename. Prepared
    /// apart from the commit, so a Library that cannot change refuses the rename first;
    /// `None` when no item names it. The caller holds the session boundary throughout.
    pub(crate) async fn prepare_template_rename(
        &self,
        from: &str,
        to: &str,
    ) -> Result<Option<PreparedConfigChange>> {
        let ((), prepared) = self
            .configuration()
            .prepare_cfg_change(ConfigMutation::Library, |cfg| {
                Ok(((), rename_template(cfg, from, to)))
            })
            .await?;
        Ok(prepared)
    }

    pub(crate) async fn commit_template_rename(
        &self,
        prepared: PreparedConfigChange,
    ) -> Result<()> {
        let configuration = self.configuration();
        configuration.commit_prepared_cfg(prepared).await?;
        self.app
            .services
            .announce_library(&*configuration.config().await)
            .await;
        Ok(())
    }

    pub(crate) async fn remove_library_item(&self, name: &str) -> Result<()> {
        self.mutate_library(LibraryMutation::Remove(name.into()))
            .await
    }
}

pub(crate) enum LibraryMutation {
    Add(LibraryItemCfg),
    Replace { name: String, item: LibraryItemCfg },
    Remove(String),
}
impl LibraryMutation {
    pub(crate) fn apply(self, cfg: &mut Config) -> Result<()> {
        match self {
            Self::Add(sc) => {
                check_library_item(cfg, &sc)?;
                if cfg.library.iter().any(|existing| existing.name == sc.name) {
                    bail!("library item {} already exists", sc.name);
                }
                cfg.library.push(sc);
                Ok(())
            }
            Self::Replace { name, item: sc } => {
                check_library_item(cfg, &sc)?;
                let idx = cfg
                    .library
                    .iter()
                    .position(|x| x.name == name)
                    .ok_or_else(|| anyhow!("no such library item: {name}"))?;
                if sc.name != name && cfg.library.iter().any(|existing| existing.name == sc.name) {
                    bail!("library item {} already exists", sc.name);
                }
                let item = cfg
                    .library
                    .get_mut(idx)
                    .ok_or_else(|| anyhow!("library item {} does not exist", sc.name))?;
                *item = sc;
                Ok(())
            }
            Self::Remove(name) => {
                if cfg.library_item(&name).is_none() {
                    bail!("no such library item: {name}");
                }
                cfg.library.retain(|s| s.name != name);
                Ok(())
            }
        }
    }
}

/// Point items at a template's new name; whether any item changed.
fn rename_template(cfg: &mut Config, from: &str, to: &str) -> bool {
    let mut changed = false;
    for item in &mut cfg.library {
        if item.agent_template == from {
            to.clone_into(&mut item.agent_template);
            changed = true;
        }
    }
    changed
}

impl Services {
    pub(crate) async fn announce_library(&self, cfg: &Config) {
        self.emit(Event::Library {
            library: cfg.library.clone(),
        });
    }
}

pub(crate) use crate::prompt::prepare_prompt;

#[cfg(test)]
#[path = "library_tests.rs"]
mod tests;
