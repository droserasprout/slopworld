//! Per-kind library file validation, loading, and save preparation.
//! The transaction owner commits prepared files with the main document.
use super::{LibraryItemCfg, LibraryItemKind};
use crate::storage::{
    target::{StorageBinding, Target},
    transaction::{Change, Mutation},
};
use anyhow::{Context, Result, bail};
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

pub(super) fn validate_library_name(name: &str) -> Result<()> {
    if name.trim().is_empty() || name == "." || name == ".." {
        bail!("library item name must be a file name");
    }
    if name.bytes().any(|b| b == b'/' || b == b'\\' || b == 0)
        || name.chars().any(|c| c.is_control())
    {
        bail!("library item name must be one safe file name");
    }
    match (
        Path::new(name).components().next(),
        Path::new(name).components().nth(1),
    ) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => bail!("library item name must be one safe file name"),
    }
}

pub(super) async fn load_library(
    dirs: &[(LibraryItemKind, PathBuf)],
) -> Result<Vec<LibraryItemCfg>> {
    let mut paths = Vec::new();
    for (kind, dir) in dirs {
        let mut entries = match tokio::fs::read_dir(dir).await {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error).with_context(|| format!("reading {}", dir.display())),
        };
        while let Some(entry) = entries.next_entry().await? {
            let path = entry.path();
            if path
                .extension()
                .is_some_and(|extension| extension == "toml")
            {
                paths.push((*kind, path));
            }
        }
    }
    paths.sort_by(|(_, a), (_, b)| a.cmp(b));

    let mut names = HashSet::new();
    let mut library = Vec::with_capacity(paths.len());
    for (kind, path) in paths {
        let text = tokio::fs::read_to_string(&path)
            .await
            .with_context(|| format!("reading library item {}", path.display()))?;
        let item: LibraryItemCfg = toml::from_str(&text)
            .with_context(|| format!("parsing library item {}", path.display()))?;
        if item.kind != kind {
            bail!(
                "library item file {} has kind {:?}, but belongs in {:?}",
                path.display(),
                item.kind,
                kind.config_dir()
            );
        }
        validate_library_name(&item.name)
            .with_context(|| format!("library item in {}", path.display()))?;
        let expected = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default();
        if expected != item.name {
            bail!(
                "library item file {} names {:?}, expected {:?}",
                path.display(),
                item.name,
                expected
            );
        }
        if !names.insert(item.name.clone()) {
            bail!("Declare library item {:?} only once.", item.name);
        }
        library.push(item);
    }
    Ok(library)
}

/// The directory that held Timer items before flows' `schedule()` replaced them. Nothing
/// loads it; startup names each item it still holds so the user can move it to a flow.
/// `storage::target` still lets undo recovery restore records here (a journal written by an
/// older daemon mid-rename), never a new commit.
pub(crate) const RETIRED_TIMERS_DIR: &str = "timers";

/// Logs one warning per `.toml` file under the retired Timers directory. Never fails: an
/// unreadable directory is one warning, and startup goes on.
pub(crate) async fn warn_retired_timers(config_root: &Path) {
    let dir = config_root.join(RETIRED_TIMERS_DIR);
    let mut entries = match tokio::fs::read_dir(&dir).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => {
            tracing::warn!(dir = %dir.display(), %error, "retired Timers directory unreadable; ignoring it");
            return;
        }
    };
    let mut names = Vec::new();
    loop {
        match entries.next_entry().await {
            Ok(Some(entry)) => {
                let path = entry.path();
                if path.extension().is_some_and(|ext| ext == "toml")
                    && let Some(name) = path.file_stem().and_then(|stem| stem.to_str())
                {
                    names.push(name.to_owned());
                }
            }
            Ok(None) => break,
            Err(error) => {
                tracing::warn!(dir = %dir.display(), %error, "retired Timers directory unreadable; ignoring the rest");
                break;
            }
        }
    }
    names.sort();
    for name in &names {
        tracing::warn!(
            timer = %name,
            path = %dir.join(format!("{name}.toml")).display(),
            "Timers are no longer supported; ignoring this timer. Use a flow with a schedule() trigger instead."
        );
    }
}

pub(crate) fn prepare_library(
    dirs: &[(LibraryItemKind, PathBuf)],
    library: &[LibraryItemCfg],
) -> Result<Vec<(PathBuf, String)>> {
    let mut names = HashSet::new();
    library
        .iter()
        .map(|item| {
            validate_library_name(&item.name)?;
            if !names.insert(&item.name) {
                bail!("Declare library item {:?} only once.", item.name);
            }
            let dir = dirs
                .iter()
                .find(|(kind, _)| *kind == item.kind)
                .map(|(_, dir)| dir)
                .ok_or_else(|| anyhow::anyhow!("unknown library item kind {:?}", item.kind))?;
            Ok((
                dir.join(format!("{}.toml", item.name)),
                toml::to_string_pretty(item)?,
            ))
        })
        .collect()
}

/// A deliberate whole-catalog replacement selects retirement here, not in the
/// transaction owner. Only the difference from disk becomes a change: an item
/// whose file already holds it is left alone (no rewrite, no sync, mtime kept),
/// so a one-item edit is one change and skips the recovery journal. Every other
/// `.toml` file in a library directory is retired; callers check the catalog
/// revision first, so those are exactly the items the edit removed.
pub(crate) async fn replacement_changes(
    binding: &StorageBinding,
    library: &[LibraryItemCfg],
) -> Result<Vec<Change>> {
    let dirs = super::Config::library_dirs_for(&binding.config.join("config.toml"));
    let mut changes = std::collections::BTreeMap::new();
    for ((path, text), item) in prepare_library(&dirs, library)?.into_iter().zip(library) {
        let plan = if stored_matches(&path, &text, item).await? {
            FilePlan::Keep
        } else {
            FilePlan::Write(text)
        };
        changes.insert(path, plan);
    }
    for (_, dir) in dirs {
        let mut entries = match tokio::fs::read_dir(dir).await {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        while let Some(entry) = entries.next_entry().await? {
            let target = entry.path();
            if target.extension().is_some_and(|ext| ext == "toml") {
                changes.entry(target).or_insert(FilePlan::Retire);
            }
        }
    }
    changes
        .into_iter()
        .filter_map(|(path, plan)| {
            let mutation = match plan {
                FilePlan::Keep => return None,
                FilePlan::Write(text) => Mutation::Replace(text),
                FilePlan::Retire => Mutation::Retire,
            };
            Some(path.strip_prefix(&binding.config).map(|relative| Change {
                target: Target::Config(relative.to_owned()),
                mutation,
            }))
        })
        .collect::<Result<_, _>>()
        .map_err(Into::into)
}

/// What one library file needs for the next catalog.
enum FilePlan {
    Keep,
    Write(String),
    Retire,
}

/// True when the file already holds `item`: byte-identical text, or a hand
/// formatted file that parses to the same item. A missing file does not match.
async fn stored_matches(path: &Path, text: &str, item: &LibraryItemCfg) -> Result<bool> {
    let stored = match tokio::fs::read_to_string(path).await {
        Ok(stored) => stored,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => {
            return Err(error).with_context(|| format!("reading library item {}", path.display()));
        }
    };
    if stored == text {
        return Ok(true);
    }
    let Ok(parsed) = toml::from_str::<LibraryItemCfg>(&stored) else {
        return Ok(false);
    };
    Ok(serde_json::to_value(&parsed)? == serde_json::to_value(item)?)
}

/// Membership and every file revision participate; a newer sibling cannot mask
/// an edit or deletion. Failure leaves the accepted catalog/revision unchanged.
pub(crate) type Revision = Vec<(PathBuf, u64, std::time::SystemTime)>;

pub(crate) fn revision(config: &Path) -> Result<Revision> {
    let mut result = Vec::new();
    for (_, directory) in super::Config::library_dirs_for(config) {
        for path in crate::paths::read_sorted_dir(&directory, Err)? {
            if path.extension().is_some_and(|ext| ext == "toml") {
                let metadata = std::fs::metadata(&path)?;
                result.push((path, metadata.len(), metadata.modified()?));
            }
        }
    }
    result.sort();
    Ok(result)
}
