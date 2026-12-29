//! Capture portable templates and register instantiated sessions.
//! The catalog owns persistence; SessionEdits coordinates guarded registration.
use super::{Application, Configuration, Services};
use crate::{agent_templates::AgentTemplate, config::SessionCfg};
use anyhow::{Context, Result, bail};
use std::sync::Arc;
pub(crate) struct TemplateOperations {
    edits: super::SessionEdits,
    configuration: Configuration,
    library: super::library::Library,
    sessions: Arc<crate::session::SessionRuntime>,
    services: Arc<Services>,
}
impl TemplateOperations {
    pub(crate) fn new(application: &Application) -> Self {
        Self {
            edits: super::SessionEdits::new(application),
            configuration: Configuration::new(application),
            library: super::library::Library::new(application),
            sessions: application.sessions.clone(),
            services: application.services.clone(),
        }
    }
}
impl TemplateOperations {
    /// The source is copied from one config snapshot, and the catalog serializes its own
    /// writes: no session lock is held across the template's synced disk writes.
    pub(crate) async fn capture_agent_template(
        &self,
        source_name: &str,
        template_name: String,
        description: String,
    ) -> Result<AgentTemplate> {
        self.configuration.reload_if_changed().await;
        let cfg = self.configuration.config().await;
        let source = cfg
            .session(source_name)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("no configured agent: {source_name}"))?;
        if source.worker {
            bail!("The daemon cannot save task-owned worker {source_name} as a template.");
        }
        let template =
            AgentTemplate::capture(template_name, description.trim().to_string(), &source)?;

        self.services.templates.create(template).await
    }

    /// Replace a definition; after a rename, the Library items that run it follow. One owned
    /// operation: a dropped request cannot leave the two stores on different names.
    pub(crate) async fn replace_agent_template(
        &self,
        name: &str,
        template: AgentTemplate,
    ) -> Result<AgentTemplate> {
        let services = self.services.clone();
        let library = self.library.clone();
        let name = name.to_owned();
        self.sessions
            .owned_session_operation(Box::pin(async move {
                // Prepare: a Library that cannot be saved refuses before anything changes.
                let references = if template.name == name {
                    None
                } else {
                    library
                        .prepare_template_rename(&name, &template.name)
                        .await?
                };
                // Commit the catalog first: it refuses stale versions and taken names.
                let saved = services
                    .templates
                    .replace(&name, template.version, template)
                    .await?;
                if let Some(references) = references {
                    library
                        .commit_template_rename(references)
                        .await
                        .with_context(|| {
                            format!(
                                "The template is now named {:?}, but Library items still use {name:?}",
                                saved.name
                            )
                        })
                        .context(super::TemplatePersistence)?;
                }
                Ok(saved)
            }))
            .await
    }

    /// Create a session from a template. The caller supplies the identity and project.
    /// The optional form supplies portable overrides. Exclude identity, state, hierarchy, credentials, and runtime fields from those overrides.
    /// Resolve project mounts at startup.
    pub(crate) async fn create_from_agent_template(
        &self,
        template_name: &str,
        name: String,
        project: String,
        overrides: Option<SessionCfg>,
        start: Option<bool>,
    ) -> Result<String> {
        let session = self
            .services
            .templates
            .instantiate(template_name, name, project, overrides, start)
            .await?;
        let name = session.name.clone();
        self.edits.add(session).await?;
        Ok(name)
    }
}

#[cfg(test)]
#[path = "template_operations_tests.rs"]
mod tests;
