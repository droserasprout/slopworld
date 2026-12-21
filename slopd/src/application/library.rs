//! Library catalog mutation policy and publication.
//! Session adapters retain configuration transaction and authorization guards.
use super::{Event, Services};
use crate::config::{Config, LibraryItemCfg, check_library_item};
use anyhow::{Result, anyhow, bail};
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct Library {
    configuration: super::Configuration,
    services: Arc<super::Services>,
}

impl Library {
    pub(crate) fn new(application: &super::Application) -> Self {
        Self {
            configuration: super::Configuration::new(application),
            services: application.services.clone(),
        }
    }

    pub(crate) async fn library(&self) -> Vec<LibraryItemCfg> {
        self.configuration.config().await.library.clone()
    }

    pub(crate) async fn add_library_item(&self, item: LibraryItemCfg) -> Result<()> {
        self.services
            .mutate_library(&self.configuration, LibraryMutation::Add(item))
            .await
    }

    pub(crate) async fn update_library_item(&self, name: &str, item: LibraryItemCfg) -> Result<()> {
        self.services
            .mutate_library(
                &self.configuration,
                LibraryMutation::Replace {
                    name: name.into(),
                    item,
                },
            )
            .await
    }

    pub(crate) async fn remove_library_item(&self, name: &str) -> Result<()> {
        self.services
            .mutate_library(&self.configuration, LibraryMutation::Remove(name.into()))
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
pub(crate) trait LibraryRuntime: Sync {
    fn reload(&self) -> impl std::future::Future<Output = ()> + Send;
    fn config(&self) -> impl std::future::Future<Output = std::sync::Arc<Config>> + Send;
    fn commit(
        &self,
        mutation: LibraryMutation,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    fn announce_projects(&self) -> impl std::future::Future<Output = ()> + Send;
}
impl Services {
    pub(crate) async fn announce_library(&self, cfg: &Config) {
        self.emit(Event::Library {
            library: cfg.library.clone(),
        });
    }
    pub(crate) async fn mutate_library(
        &self,
        runtime: &impl LibraryRuntime,
        mutation: LibraryMutation,
    ) -> Result<()> {
        runtime.reload().await;
        let announce_projects = matches!(mutation, LibraryMutation::Replace { .. });
        runtime.commit(mutation).await?;
        if announce_projects {
            runtime.announce_projects().await;
        }
        self.announce_library(&*runtime.config().await).await;
        Ok(())
    }
}

pub(crate) use crate::prompt::prepare_prompt;

#[cfg(test)]
#[path = "library_tests.rs"]
mod tests;
