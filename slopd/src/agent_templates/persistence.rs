//! Catalog persistence: stage complete generations, then atomically publish their index.
//! Template definitions and validation belong to the parent module.

use super::*;

const INDEX_FILE: &str = ".index.toml";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TemplateIndex {
    next_version: u64,
    generation: String,
}

fn saved_template(text: &str) -> Result<AgentTemplate> {
    let mut record = serde_json::to_value(toml::from_str::<toml::Value>(text)?)?;
    if let Some(defaults) = record.get_mut("defaults") {
        crate::config::AgentPermissions::upgrade_record(defaults);
    }
    Ok(serde_json::from_value(record)?)
}

impl AgentTemplateStore {
    pub(crate) async fn load(path: &Path) -> Result<Self> {
        let index_path = path.join(INDEX_FILE);
        let text = match tokio::fs::read_to_string(&index_path).await {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => {
                return Err(error).with_context(|| format!("reading {}", index_path.display()));
            }
        };
        let index: TemplateIndex =
            toml::from_str(&text).with_context(|| format!("parsing {}", index_path.display()))?;
        // An index cannot redirect loading outside the catalog.
        if !index
            .generation
            .strip_prefix("generation-")
            .is_some_and(crate::storage_id::valid)
        {
            bail!("invalid agent template generation {:?}", index.generation);
        }
        let directory = path.join(&index.generation);
        let mut store = Self {
            next_version: index.next_version,
            templates: Vec::new(),
        };
        let mut entries = tokio::fs::read_dir(&directory)
            .await
            .with_context(|| format!("reading {}", path.display()))?;
        let mut files = Vec::new();
        while let Some(entry) = entries.next_entry().await? {
            let file = entry.path();
            if file
                .extension()
                .is_some_and(|extension| extension == "toml")
                && file.file_name().and_then(|name| name.to_str()) != Some(INDEX_FILE)
            {
                files.push(file);
            }
        }
        files.sort();
        for file in files {
            let text = tokio::fs::read_to_string(&file)
                .await
                .with_context(|| format!("reading {}", file.display()))?;
            let template =
                saved_template(&text).with_context(|| format!("parsing {}", file.display()))?;
            let expected = file
                .file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            if expected != template.name {
                bail!(
                    "agent template file {} names {:?}, expected {:?}",
                    file.display(),
                    template.name,
                    expected
                );
            }
            store.templates.push(template);
        }
        store.normalize_versions()?;
        store.validate()?;
        Ok(store)
    }

    /// Callers serialize saves; pruning assumes no other generation is staged.
    pub(crate) async fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        tokio::fs::create_dir_all(path).await?;
        let previous = tokio::fs::read_to_string(path.join(INDEX_FILE))
            .await
            .ok()
            .and_then(|text| toml::from_str::<TemplateIndex>(&text).ok())
            .map(|index| index.generation);
        let id = crate::storage_id::allocate(|id| {
            match path.join(format!("generation-{id}")).symlink_metadata() {
                Ok(_) => Ok(true),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
                Err(e) => Err(e.into()),
            }
        })?;
        let generation = format!("generation-{id}");
        let committed = generation.clone();
        let directory = path.join(&generation);
        tokio::fs::create_dir(&directory).await?;
        let staged = async {
            for template in &self.templates {
                let file = directory.join(format!("{}.toml", template.name));
                crate::paths::write_atomic_async(
                    &file,
                    &toml::to_string_pretty(template)?,
                    Some(0o600),
                )
                .await?;
            }
            let index = TemplateIndex {
                next_version: self.next_version,
                generation,
            };
            // This rename is the sole commit point. Until then loading uses the
            // previous generation, or an empty catalog before the first commit.
            crate::paths::write_atomic_async(
                &path.join(INDEX_FILE),
                &toml::to_string_pretty(&index)?,
                Some(0o600),
            )
            .await
        }
        .await;
        if staged.is_err() {
            drop(tokio::fs::remove_dir_all(&directory).await);
            return staged;
        }
        // Keep the previous generation: a reader may hold its index.
        prune_generations(
            path,
            &[committed.as_str(), previous.as_deref().unwrap_or("")],
        )
        .await;
        Ok(())
    }
}

async fn prune_generations(path: &Path, keep: &[&str]) {
    let Ok(mut entries) = tokio::fs::read_dir(path).await else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let generation = name
            .strip_prefix("generation-")
            .is_some_and(crate::storage_id::valid);
        if generation
            && !keep.contains(&name)
            && let Err(error) = tokio::fs::remove_dir_all(entry.path()).await
        {
            tracing::warn!(%error, generation = name, "removing an old agent template generation failed");
        }
    }
}

#[cfg(test)]
#[path = "persistence_tests.rs"]
mod tests;
