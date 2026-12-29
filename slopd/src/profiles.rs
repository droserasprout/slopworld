//! SlopWorld's own app profiles: named copies of an agent CLI's configuration home.
//!
//! An app preset lists its profile paths (`~/.claude`, `~/.claude.json`); each agent of that
//! app gets the paths of its chosen profile mounted over them, so agents never share the
//! host's own configuration. Hooks and MCP servers an agent adds stay inside SlopWorld.
//! A profile lives under `<data>/profiles/<app>/<name>/`, laid out like a home directory.
//! Project paths (Claude's `~/.claude/memory`) hold one directory per persistent project ID, so
//! agents of a profile share them within a project and never across projects.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Serialize;

use crate::config::ProjectCfg;
use crate::presets::{SandboxPreset, Table};

/// The profile an agent uses when it names none.
pub(crate) const DEFAULT: &str = "default";
const PROJECT_MEMORY: &str = "project-memory";

/// What SlopWorld knows about an app with profiles.
pub(crate) struct App {
    pub(crate) name: &'static str,
    pub(crate) label: &'static str,
    /// The login, relative to the profile directory.
    pub(crate) credentials: &'static str,
    /// Import never copies these, relative to the home directory: logins, transcripts,
    /// history and per-machine state.
    pub(crate) never_import: &'static [&'static str],
    /// Keys of a JSON state file worth importing; the rest is per-machine state.
    pub(crate) state_keys: &'static [(&'static str, &'static [&'static str])],
    /// Directories relative to the home directory that agents see per project: stored at
    /// `<profile>/project-memory/<project-id>/<path>/` and mounted at `~/<path>`.
    pub(crate) project_paths: &'static [&'static str],
}

pub(crate) const APPS: &[App] = &[
    App {
        name: "claude",
        label: "Claude Code",
        credentials: ".claude/.credentials.json",
        never_import: &[
            ".claude/.credentials.json",
            ".claude/projects",
            ".claude/memory",
            ".claude/sessions",
            ".claude/session-env",
            ".claude/shell-snapshots",
            ".claude/file-history",
            ".claude/paste-cache",
            ".claude/todos",
            ".claude/backups",
            ".claude/cache",
            ".claude/statsig",
            ".claude/ide",
            ".claude/debug",
            ".claude/history.jsonl",
            ".claude/.last-cleanup",
        ],
        state_keys: &[(
            ".claude.json",
            &[
                "mcpServers",
                "hasCompletedOnboarding",
                "lastOnboardingVersion",
                "lastReleaseNotesSeen",
            ],
        )],
        // Auto memory, pointed here by the preset's `shared-memory` feature. Claude's default
        // location is under the private `~/.claude/projects`, which no other agent sees.
        project_paths: &[".claude/memory"],
    },
    App {
        name: "codex",
        label: "Codex",
        credentials: ".codex/auth.json",
        never_import: &[
            ".codex/auth.json",
            ".codex/sessions",
            ".codex/archived_sessions",
            ".codex/log",
            ".codex/history.jsonl",
            ".codex/.tmp",
            ".codex/tmp",
            ".codex/cache",
            ".codex/installation_id",
            ".codex/version.json",
        ],
        state_keys: &[],
        project_paths: &[],
    },
];

pub(crate) fn app(name: &str) -> Option<&'static App> {
    APPS.iter().find(|app| app.name == name)
}

pub(crate) fn root() -> PathBuf {
    crate::paths::data_root().join("profiles")
}

/// Deleted projects can leave memory in profiles. Reserve those IDs as long as
/// their directories exist, just as the workspace allocator reserves cache IDs.
pub(crate) fn retains_project(profiles: &Path, id: &str) -> Result<bool> {
    for app in APPS.iter().filter(|app| !app.project_paths.is_empty()) {
        let entries = match std::fs::read_dir(profiles.join(app.name)) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error).context("reading profiles for project memory"),
        };
        for entry in entries {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            match std::fs::symlink_metadata(entry.path().join(PROJECT_MEMORY).join(id)) {
                Ok(_) => return Ok(true),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error).context("checking retained project memory"),
            }
        }
    }
    Ok(false)
}

/// A profile name: one path component a person can type.
pub(crate) fn check_name(name: &str) -> Result<()> {
    anyhow::ensure!(
        !name.is_empty()
            && name.len() <= 64
            && !name.starts_with('.')
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')),
        "A profile name uses letters, digits, '-', '_' and '.', and does not start with '.'."
    );
    Ok(())
}

/// The profile an agent asked for, or the default one.
pub(crate) fn name_of(s: &crate::config::SessionCfg) -> &str {
    let name = s.profile.trim();
    if name.is_empty() { DEFAULT } else { name }
}

pub(crate) fn dir(app: &str, name: &str) -> Result<PathBuf> {
    anyhow::ensure!(self::app(app).is_some(), "{app:?} has no profiles.");
    check_name(name)?;
    Ok(root().join(app).join(name))
}

/// Where a home path lives inside a profile directory.
pub(crate) fn path_in(profile: &Path, host: &str) -> Result<PathBuf> {
    let home = dirs::home_dir().context("no home directory")?;
    let rel = Path::new(host)
        .strip_prefix(&home)
        .with_context(|| format!("profile path {host} is not in the home directory"))?;
    anyhow::ensure!(
        rel.components()
            .all(|part| matches!(part, std::path::Component::Normal(_))),
        "profile path {host} must be a plain path"
    );
    Ok(profile.join(rel))
}

/// A profile path whose name has an extension (`.claude.json`) is a file; others are directories.
fn is_file(host: &str) -> bool {
    Path::new(host).extension().is_some()
}

/// The app presets that declare profile paths, in catalog order.
pub(crate) fn presets(table: &Table) -> impl Iterator<Item = &SandboxPreset> {
    table
        .sandbox
        .iter()
        .filter(|preset| !preset.profile.is_empty() && app(&preset.name).is_some())
}

fn expanded(preset: &SandboxPreset, environment: &crate::desktop::Environment) -> Vec<String> {
    preset
        .profile
        .iter()
        .map(|raw| environment.expand(raw))
        .filter(|path| !path.is_empty())
        .collect()
}

/// Mounts for a launch: each profile path of each app preset, from the agent's profile,
/// then the agent's project directory of each project path.
/// Shallow paths first, so a file inside a profile directory lands on top of it.
/// Only names the paths; [`prepare`] refuses a profile that does not exist.
pub(crate) fn binds(
    s: &crate::config::SessionCfg,
    p: &ProjectCfg,
    presets: &[&SandboxPreset],
    environment: &crate::desktop::Environment,
) -> Result<Vec<(String, String)>> {
    Ok(mounts(s, p, presets, environment)?
        .into_iter()
        .map(|mount| (mount.source, mount.host))
        .collect())
}

/// The shared-memory feature may only point Claude at a mounted project path.
pub(crate) fn has_project_memory(
    s: &crate::config::SessionCfg,
    p: &ProjectCfg,
    presets: &[&SandboxPreset],
    environment: &crate::desktop::Environment,
) -> Result<bool> {
    Ok(mounts(s, p, presets, environment)?
        .iter()
        .any(|mount| mount.nested))
}

struct Mount {
    source: String,
    host: String,
    /// The mount point is inside another profile mount, so it is never made on the host.
    nested: bool,
}

fn mounts(
    s: &crate::config::SessionCfg,
    p: &ProjectCfg,
    presets: &[&SandboxPreset],
    environment: &crate::desktop::Environment,
) -> Result<Vec<Mount>> {
    let mut out = Vec::new();
    for preset in presets.iter().filter(|preset| !preset.profile.is_empty()) {
        let Some(app) = app(&preset.name) else {
            continue;
        };
        let profile = dir(app.name, name_of(s))?;
        let paths = expanded(preset, environment);
        for host in &paths {
            let source = path_in(&profile, host)?;
            out.push(Mount {
                source: source.to_string_lossy().into_owned(),
                host: host.clone(),
                nested: false,
            });
        }
        out.extend(project_mounts(app, &profile, &paths, p)?);
    }
    out.sort_by_key(|mount| Path::new(&mount.host).components().count());
    Ok(out)
}

/// The project's directory of each project path that lies inside one of the preset's
/// profile directories. Temporary workspaces and drafts share none.
fn project_mounts(
    app: &App,
    profile: &Path,
    paths: &[String],
    project: &ProjectCfg,
) -> Result<Vec<Mount>> {
    if project.temp || project.id.is_empty() || app.project_paths.is_empty() {
        return Ok(Vec::new());
    }
    anyhow::ensure!(
        crate::storage_id::valid(&project.id),
        "invalid project identity"
    );
    let home = dirs::home_dir().context("no home directory")?;
    let mut out = Vec::new();
    for rel in app.project_paths {
        let host = home.join(rel);
        let inside = paths
            .iter()
            .any(|path| !is_file(path) && host.starts_with(path) && host != Path::new(path));
        if !inside {
            continue;
        }
        out.push(Mount {
            source: profile
                .join(PROJECT_MEMORY)
                .join(&project.id)
                .join(rel)
                .to_string_lossy()
                .into_owned(),
            host: host.to_string_lossy().into_owned(),
            nested: true,
        });
    }
    Ok(out)
}

/// Launch only: make the profile's paths exist, so a mount never falls back to the
/// sandbox's throwaway home. A JSON file starts as `{}`, which the CLIs accept as empty.
pub(crate) fn prepare(
    s: &crate::config::SessionCfg,
    p: &ProjectCfg,
    presets: &[&SandboxPreset],
    environment: &crate::desktop::Environment,
) -> Result<()> {
    let name = name_of(s);
    for app in presets.iter().filter_map(|preset| {
        (!preset.profile.is_empty())
            .then(|| app(&preset.name))
            .flatten()
    }) {
        anyhow::ensure!(
            dir(app.name, name)?.is_dir(),
            "The {} profile {name:?} does not exist yet: import it from this computer or start it empty, then start the agent again.",
            app.label
        );
    }
    for mount in mounts(s, p, presets, environment)? {
        create_entry(Path::new(&mount.source), &mount.host)?;
        if !mount.nested {
            create_mount_point(&mount.host)?;
        }
    }
    Ok(())
}

/// Serializes the daemon's own read-modify-write of profile state files between launches.
/// Running agents rewrite the same files without it; see [`trust_folder_in_state`].
static STATE_WRITES: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Launch only: mark the agent's folder trusted in its Claude profile. Claude otherwise stops
/// at its folder-trust question, whose default answer exits, and startup input would answer
/// it. The sandbox is the boundary here, as `sandbox::codex` says for Codex. A no-op without
/// a Claude profile preset.
pub(crate) fn trust_folder(
    s: &crate::config::SessionCfg,
    presets: &[&SandboxPreset],
    environment: &crate::desktop::Environment,
    folder: &str,
    repository: Option<&Path>,
) -> Result<()> {
    let Some(preset) = presets
        .iter()
        .find(|preset| preset.name == "claude" && !preset.profile.is_empty())
    else {
        return Ok(());
    };
    let Some(host) = expanded(preset, environment)
        .into_iter()
        .find(|host| host.ends_with(".claude.json"))
    else {
        return Ok(());
    };
    let state = path_in(&dir("claude", name_of(s))?, &host)?;
    trust_folder_in_state(&state, &FolderTrust::of(folder, repository))
}

/// Which `projects` entries answer Claude's folder trust question for a launch folder.
#[derive(Debug, PartialEq)]
struct FolderTrust {
    /// The entry to write when none of `accepted` is trusted.
    key: String,
    accepted: Vec<String>,
}

impl FolderTrust {
    /// Claude looks at the physical working directory and its parents. In a Git checkout it
    /// stops at the checkout's top and then asks about the main repository, so nothing above
    /// or between counts. `repository` is the Git common directory of a linked worktree.
    ///
    /// Worktrees share their repository's entry, and temporary projects outside Git share one
    /// for their root. Another Claude of the profile can rewrite the file from an older copy
    /// and drop a new entry; a shared one is written once, not at every launch, and an entry
    /// per errand or worktree would grow the file forever.
    fn of(folder: &str, repository: Option<&Path>) -> Self {
        // Components drop a trailing slash.
        let physical = |path: &Path| {
            std::fs::canonicalize(path).unwrap_or_else(|_| path.components().collect())
        };
        let text = |path: &Path| path.to_string_lossy().into_owned();
        let folder = physical(Path::new(folder));
        // A bare repository is its own common directory.
        let repository = repository.map(|common| {
            let common = physical(common);
            match common.parent() {
                Some(main) if common.ends_with(".git") => main.to_owned(),
                _ => common,
            }
        });
        let top = folder.ancestors().find(|path| path.join(".git").exists());
        let mut accepted: Vec<String> = folder
            .ancestors()
            .take_while(|path| top.is_none_or(|top| path.starts_with(top)))
            .map(text)
            .collect();
        let temp_root = physical(Path::new(crate::paths::TEMP_ROOT));
        let key = match &repository {
            Some(repository) => text(repository),
            None if top.is_none() && folder.starts_with(&temp_root) => text(&temp_root),
            None => text(&folder),
        };
        accepted.extend(repository.as_deref().map(text));
        Self { key, accepted }
    }
}

/// Set `hasTrustDialogAccepted` for the launch folder unless Claude already accepts an entry.
/// A running agent of the same profile may rewrite the file at any time: touch it only
/// when trust is missing, write in place (its mount keeps this inode), and never replace
/// state that does not parse.
fn trust_folder_in_state(state: &Path, trust: &FolderTrust) -> Result<()> {
    let _writes = STATE_WRITES
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let text =
        std::fs::read_to_string(state).with_context(|| format!("reading {}", state.display()))?;
    let mut root: serde_json::Value =
        serde_json::from_str(&text).with_context(|| format!("reading {}", state.display()))?;
    let root_map = root
        .as_object_mut()
        .with_context(|| format!("{} is not a JSON object", state.display()))?;
    let projects = root_map
        .entry("projects")
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .with_context(|| format!("{} has malformed projects", state.display()))?;
    let trusted = |key: &String| {
        projects
            .get(key)
            .and_then(|entry| entry.get("hasTrustDialogAccepted"))
            .and_then(serde_json::Value::as_bool)
            == Some(true)
    };
    if trust.accepted.iter().any(trusted) {
        return Ok(());
    }
    let folder = trust.key.as_str();
    let entry = projects
        .entry(folder)
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .with_context(|| format!("{} has a malformed entry for {folder}", state.display()))?;
    // Claude reads these fields of a project entry without defaults.
    for (key, empty) in [
        ("allowedTools", serde_json::json!([])),
        ("mcpContextUris", serde_json::json!([])),
        ("mcpServers", serde_json::json!({})),
        ("enabledMcpjsonServers", serde_json::json!([])),
        ("disabledMcpjsonServers", serde_json::json!([])),
        (
            "hasClaudeMdExternalIncludesApproved",
            serde_json::json!(false),
        ),
        (
            "hasClaudeMdExternalIncludesWarningShown",
            serde_json::json!(false),
        ),
    ] {
        entry.entry(key).or_insert(empty);
    }
    entry.insert(
        "hasTrustDialogAccepted".into(),
        serde_json::Value::Bool(true),
    );
    let text = serde_json::to_string_pretty(&root)?;
    std::fs::write(state, text).with_context(|| format!("writing {}", state.display()))
}

/// The sandbox sees the host's home, so bwrap would create a missing mount point there as an
/// empty file, which the host CLI then reads as a corrupt `~/.claude.json`. Make it first, the
/// way the CLI would: a JSON file as `{}`, others empty. An existing entry is never touched.
fn create_mount_point(host: &str) -> Result<()> {
    let path = Path::new(host);
    if std::fs::symlink_metadata(path).is_ok() {
        return Ok(());
    }
    if !is_file(host) {
        return match std::fs::create_dir(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
            Err(error) => Err(error).with_context(|| format!("creating {host}")),
        };
    }
    // create_new: never truncate a file that appeared since, such as one the host CLI is
    // writing right now.
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(mut file) => {
            use std::io::Write;
            let empty: &[u8] = if host.ends_with(".json") {
                b"{}\n"
            } else {
                b""
            };
            file.write_all(empty)
                .with_context(|| format!("writing {host}"))
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error).with_context(|| format!("creating {host}")),
    }
}

fn create_entry(source: &Path, host: &str) -> Result<()> {
    if std::fs::symlink_metadata(source).is_ok() {
        return Ok(());
    }
    if let Some(parent) = source.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if is_file(host) {
        let empty = if host.ends_with(".json") { "{}" } else { "" };
        std::fs::write(source, empty).with_context(|| format!("creating {}", source.display()))
    } else {
        std::fs::create_dir_all(source).with_context(|| format!("creating {}", source.display()))
    }
}

/// The profile copy a private path inside a profile path is seeded from, so an agent's own
/// transcripts start from the profile rather than from the host.
pub(crate) fn seed_source(
    s: &crate::config::SessionCfg,
    p: &ProjectCfg,
    presets: &[&SandboxPreset],
    environment: &crate::desktop::Environment,
    host: &str,
) -> Option<String> {
    let binds = binds(s, p, presets, environment).ok()?;
    binds.iter().rev().find_map(|(source, root)| {
        let rel = Path::new(host).strip_prefix(root).ok()?;
        Some(Path::new(source).join(rel).to_string_lossy().into_owned())
    })
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Profile {
    pub(crate) app: String,
    pub(crate) name: String,
    pub(crate) path: String,
    pub(crate) logged_in: bool,
    pub(crate) modified: u64,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct AppInfo {
    pub(crate) name: String,
    pub(crate) label: String,
    pub(crate) paths: Vec<String>,
}

pub(crate) fn apps(table: &Table) -> Vec<AppInfo> {
    presets(table)
        .filter_map(|preset| {
            let app = app(&preset.name)?;
            Some(AppInfo {
                name: app.name.into(),
                label: app.label.into(),
                paths: preset.profile.clone(),
            })
        })
        .collect()
}

pub(crate) fn list(table: &Table) -> Vec<Profile> {
    let mut out = Vec::new();
    for info in apps(table) {
        let Some(app) = app(&info.name) else { continue };
        let Ok(entries) = std::fs::read_dir(root().join(app.name)) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if check_name(&name).is_err() || !entry.path().is_dir() {
                continue;
            }
            let modified = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |since| since.as_secs());
            out.push(Profile {
                app: app.name.into(),
                logged_in: entry.path().join(app.credentials).is_file(),
                path: entry.path().to_string_lossy().into_owned(),
                name,
                modified,
            });
        }
    }
    out.sort_by(|a, b| (&a.app, &a.name).cmp(&(&b.app, &b.name)));
    out
}

/// A new profile, empty or with this computer's configuration copied in.
pub(crate) fn create(table: &Table, app_name: &str, name: &str, from_host: bool) -> Result<()> {
    let preset = preset_of(table, app_name)?;
    let profile = dir(app_name, name)?;
    create_initialized(&profile, name, |profile| {
        let environment = crate::desktop::Environment::inherited();
        for host in expanded(preset, &environment) {
            create_entry(&path_in(profile, &host)?, &host)?;
        }
        if from_host {
            import_into(
                preset,
                app(app_name).context("unknown app")?,
                profile,
                &environment,
            )?;
        }
        Ok(())
    })
}

fn create_initialized(
    profile: &Path,
    name: &str,
    initialize: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    anyhow::ensure!(
        std::fs::symlink_metadata(profile).is_err(),
        "A profile named {name:?} already exists."
    );
    let parent = profile
        .parent()
        .context("profile has no parent directory")?;
    std::fs::create_dir_all(parent)?;
    let stage = tempfile::Builder::new()
        .prefix(CREATING)
        .tempdir_in(parent)?;
    initialize(stage.path())?;

    // Publication owns the name. A competing create or failed import only drops its
    // own staging directory, and launch and inventory see the profile after initialization.
    use nix::fcntl::{RenameFlags, renameat2};
    match renameat2(
        None,
        stage.path(),
        None,
        profile,
        RenameFlags::RENAME_NOREPLACE,
    ) {
        Ok(()) => {
            // The published directory is no longer the staging path to clean up.
            drop(stage.keep());
            Ok(())
        }
        Err(nix::errno::Errno::EEXIST) => anyhow::bail!("A profile named {name:?} already exists."),
        Err(error) => Err(error).with_context(|| format!("publishing profile {name:?}")),
    }
}

fn preset_of<'a>(table: &'a Table, app_name: &str) -> Result<&'a SandboxPreset> {
    presets(table)
        .find(|preset| preset.name == app_name)
        .with_context(|| format!("{app_name:?} has no profiles."))
}

/// Copy this computer's configuration into a profile: settings, instructions, skills,
/// plugins and MCP servers. Logins, transcripts and history are never copied, and the
/// profile's own login stays. Files are rewritten in place, so running agents keep
/// their mounts.
pub(crate) fn import(table: &Table, app_name: &str, name: &str) -> Result<()> {
    let preset = preset_of(table, app_name)?;
    let app = app(app_name).context("unknown app")?;
    let profile = dir(app_name, name)?;
    anyhow::ensure!(profile.is_dir(), "The profile {name:?} does not exist.");
    import_into(
        preset,
        app,
        &profile,
        &crate::desktop::Environment::inherited(),
    )
}

fn import_into(
    preset: &SandboxPreset,
    app: &App,
    profile: &Path,
    environment: &crate::desktop::Environment,
) -> Result<()> {
    let home = dirs::home_dir().context("no home directory")?;
    let skip: Vec<PathBuf> = app.never_import.iter().map(|rel| home.join(rel)).collect();
    for host in expanded(preset, environment) {
        let target = path_in(profile, &host)?;
        let rel = Path::new(&host)
            .strip_prefix(&home)?
            .to_string_lossy()
            .into_owned();
        if let Some((_, keys)) = app.state_keys.iter().find(|(file, _)| *file == rel) {
            merge_state(Path::new(&host), &target, keys)?;
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&host) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        let mut skip = skip.clone();
        // Databases hold per-machine state, conversations and memories.
        for entry in std::fs::read_dir(&host)?.flatten() {
            if entry.file_name().to_string_lossy().contains(".sqlite") {
                skip.push(entry.path());
            }
        }
        crate::sandbox::copy_tree(Path::new(&host), &target, &skip)
            .with_context(|| format!("importing {host}"))?;
    }
    Ok(())
}

/// Copy only `keys` of a JSON state file into the profile's copy, keeping its other keys.
fn merge_state(host: &Path, target: &Path, keys: &[&str]) -> Result<()> {
    let Ok(text) = std::fs::read_to_string(host) else {
        return Ok(());
    };
    let source: serde_json::Value =
        serde_json::from_str(&text).with_context(|| format!("reading {}", host.display()))?;
    let mut merged: serde_json::Map<String, serde_json::Value> = std::fs::read_to_string(target)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    for key in keys {
        if let Some(value) = source.get(*key) {
            merged.insert((*key).to_string(), value.clone());
        }
    }
    let text = serde_json::to_string_pretty(&merged)?;
    // In place: a running agent's mount keeps this inode.
    std::fs::write(target, text).with_context(|| format!("writing {}", target.display()))
}

/// Where a deleted profile waits for removal: a hidden sibling, so the rename stays on one
/// filesystem and `list` (which skips names starting with '.') no longer shows it.
const DETACHED: &str = ".deleting-";
const CREATING: &str = ".creating-";

/// A profile renamed out of its name, still to be removed.
#[must_use = "a detached profile stays on disk until removed or swept at the next start"]
pub(crate) struct DetachedProfile(PathBuf);

impl DetachedProfile {
    /// Remove the tree, which can be large. Runs without the session boundary; a failure
    /// leaves it for the startup sweep.
    pub(crate) fn remove(self) -> Result<()> {
        std::fs::remove_dir_all(&self.0).with_context(|| format!("deleting {}", self.0.display()))
    }
}

/// Delete a profile, first step: rename it away. Agents choosing it cannot start until it
/// exists again. The caller holds the session boundary, so no agent starts on it meanwhile.
pub(crate) fn detach(app_name: &str, name: &str) -> Result<DetachedProfile> {
    let profile = dir(app_name, name)?;
    anyhow::ensure!(profile.is_dir(), "The profile {name:?} does not exist.");
    let detached = profile.with_file_name(format!("{DETACHED}{}", uuid::Uuid::new_v4()));
    std::fs::rename(&profile, &detached)
        .with_context(|| format!("deleting {}", profile.display()))?;
    Ok(DetachedProfile(detached))
}

/// Creations and deletions a previous run started but did not finish. Startup only:
/// directories with these prefixes may belong to active requests during operation.
pub(crate) fn leftover_profile_dirs() -> Vec<DetachedProfile> {
    let Ok(apps) = std::fs::read_dir(root()) else {
        return Vec::new();
    };
    apps.flatten()
        .filter_map(|app| std::fs::read_dir(app.path()).ok())
        .flat_map(|entries| entries.flatten())
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with(DETACHED) || name.starts_with(CREATING)
        })
        .map(|entry| DetachedProfile(entry.path()))
        .collect()
}

/// The apps with profiles an agent runs, by its resolved sandbox presets.
pub(crate) fn apps_of(
    cfg: &crate::config::Config,
    s: &crate::config::SessionCfg,
    table: &Table,
) -> Vec<&'static str> {
    // App presets are never switch-owned, so the app and agent lists and what they require
    // are enough; the full resolution would log ignored presets on every session view.
    // Flattening features never changes the sandbox list, so the stored app is enough.
    let mut pending: Vec<String> = table
        .app(&cfg.command_name(s))
        .map(|command| command.sandbox.clone())
        .unwrap_or_default();
    pending.extend(s.sandbox.iter().cloned());
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    while let Some(name) = pending.pop() {
        if !seen.insert(name.clone()) {
            continue;
        }
        let Some(preset) = table.sandbox(&name) else {
            continue;
        };
        pending.extend(preset.requires.iter().cloned());
        if !preset.profile.is_empty()
            && let Some(app) = app(&preset.name)
            && !out.contains(&app.name)
        {
            out.push(app.name);
        }
    }
    out
}

/// The agents on each profile: `(app, profile, agent)`. `agents` are the profile owners,
/// temporary workers and errands included (`SessionRuntime::agent_owners`).
pub(crate) fn users(
    cfg: &crate::config::Config,
    agents: &[crate::config::SessionCfg],
    table: &Table,
) -> Vec<(&'static str, String, String)> {
    agents
        .iter()
        .flat_map(|s| {
            apps_of(cfg, s, table)
                .into_iter()
                .map(|app| (app, name_of(s).to_string(), s.name.clone()))
        })
        .collect()
}

/// The profile an agent's app reads, for clients to offer creating it before a start. With
/// several apps, the first whose profile is missing: after creating it, the client looks again.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct LaunchProfile {
    pub(crate) app: String,
    pub(crate) label: String,
    pub(crate) name: String,
    pub(crate) missing: bool,
}

pub(crate) fn launch_profile(
    cfg: &crate::config::Config,
    s: &crate::config::SessionCfg,
    table: &Table,
) -> Option<LaunchProfile> {
    let name = name_of(s);
    let profiles: Vec<LaunchProfile> = apps_of(cfg, s, table)
        .into_iter()
        .filter_map(app)
        .map(|app| LaunchProfile {
            app: app.name.into(),
            label: app.label.into(),
            name: name.into(),
            missing: !dir(app.name, name).is_ok_and(|dir| dir.is_dir()),
        })
        .collect();
    let missing = profiles.iter().position(|profile| profile.missing);
    profiles.into_iter().nth(missing.unwrap_or(0))
}

/// One account's login among an app's profiles, for usage polling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Login {
    /// Stable account identity; the credential path when the login names no account.
    pub(crate) account: String,
    /// Profiles logged in to this account, default first.
    pub(crate) profiles: Vec<String>,
    /// The login file read for this account: the first profile's.
    pub(crate) path: PathBuf,
}

/// Every account an app's profiles are logged in to, the default profile's first. Profiles on
/// one account share it, so usage is read once per account rather than once per profile.
pub(crate) fn logins(app_name: &str) -> Vec<Login> {
    let Some(app) = app(app_name) else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(root().join(app.name)) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| check_name(name).is_ok())
        .collect();
    names.sort_by_key(|name| (name != DEFAULT, name.clone()));
    let mut out: Vec<Login> = Vec::new();
    for name in names {
        let profile = root().join(app.name).join(&name);
        let path = profile.join(app.credentials);
        if !path.is_file() {
            continue;
        }
        let account =
            account_of(app, &profile, &path).unwrap_or_else(|| path.to_string_lossy().into_owned());
        match out.iter_mut().find(|login| login.account == account) {
            Some(login) => login.profiles.push(name),
            None => out.push(Login {
                account,
                profiles: vec![name],
                path,
            }),
        }
    }
    out
}

/// The account a login belongs to: never its tokens, only the identity the CLI stores.
fn account_of(app: &App, profile: &Path, credentials: &Path) -> Option<String> {
    let read = |path: &Path| -> Option<serde_json::Value> {
        serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
    };
    let text = |value: Option<&serde_json::Value>| {
        value?
            .as_str()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
    };
    let login = read(credentials)?;
    match app.name {
        "claude" => text(login.pointer("/claudeAiOauth/accountUuid")).or_else(|| {
            // Older logins keep the account only in the state file.
            text(read(&profile.join(".claude.json"))?.pointer("/oauthAccount/accountUuid"))
        }),
        "codex" => text(login.pointer("/tokens/account_id")),
        _ => None,
    }
}

#[cfg(test)]
#[path = "profiles_tests.rs"]
mod tests;
