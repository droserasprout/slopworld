//! Verify checkout identity and mount isolation; recognize completed interrupted allocations.
use super::{Store, Worktree, WorktreePhase, git};
use crate::config::{Config, ProjectCfg, expand};
use anyhow::{Result, anyhow, bail};
use std::path::Path;
/// Turn a caller's checkout selector into a worktree ID: `main` (the primary checkout),
/// an ID, or the one worktree of this project with that name. A selector that is both
/// `main` or an ID and some worktree's name is refused rather than silently picking one
/// checkout; `check_name` keeps new names out of that space. Unknown selectors pass
/// through so `resolve` reports them; sessions store only IDs.
pub(crate) fn selected_id(store: &Store, p: &ProjectCfg, selector: &str) -> Result<String> {
    let rows = || {
        store
            .worktrees
            .iter()
            .filter(|w| w.project_id == p.id && !p.id.is_empty())
    };
    if selector.is_empty() {
        return Ok(String::new());
    }
    let mut named = rows().filter(|w| w.name == selector);
    let named = (named.next(), named.next());
    let literal = selector == "main" || rows().any(|w| w.id == selector);
    match (literal, named) {
        // `main`, an ID, or an unknown selector for `resolve` to judge.
        (_, (None, _)) => Ok(selector.to_string()),
        (true, (Some(w), _)) => bail!(
            "{selector} in project {} is both {} and the name of worktree {}; rename that worktree",
            p.name,
            if selector == "main" {
                "the main checkout"
            } else {
                "a worktree ID"
            },
            w.id
        ),
        (false, (Some(w), None)) => Ok(w.id.clone()),
        (false, (Some(_), Some(_))) => bail!(
            "several worktrees in project {} are named {selector}; use an ID",
            p.name
        ),
    }
}
pub(crate) async fn resolve(store: &Store, p: &ProjectCfg, id: &str) -> Result<ProjectCfg> {
    if id.is_empty() || id == "main" {
        super::validated_metadata_paths(Path::new(&expand(&p.dir)), None)?;
        let mut primary = p.clone();
        primary.worktree_repository = None;
        return Ok(primary);
    }
    let w = store
        .worktrees
        .iter()
        .find(|w| w.id == id && w.project_id == p.id && !p.id.is_empty())
        .ok_or_else(|| anyhow!("no worktree {id} in project {}", p.name))?;
    verify_checkout(w).await?;
    let original = std::path::PathBuf::from(expand(&p.dir)).canonicalize()?;
    for mount in &p.mounts {
        // The sandbox expands destinations, so `~/...` and `$HOME/...` are absolute too.
        let fixed_in_original = Path::new(&expand(&mount.to)).is_absolute()
            && Path::new(&crate::config::mount_target(p, &mount.to)).starts_with(&original);
        if mount.mode == crate::config::MountMode::Cache {
            crate::sandbox::cache::validate(p, mount)?;
            if fixed_in_original {
                bail!("cache destination must be relative to follow the selected worktree");
            }
            continue;
        }
        if mount.mode == crate::config::MountMode::Hide {
            // Hide rows have no source. The sandbox hides `to` against the resolved
            // worktree directory; an absolute path inside the original checkout would
            // silently keep pointing there instead of following the worktree.
            if fixed_in_original {
                bail!(
                    "Hidden path {} is inside the original checkout. Make it relative to the project directory so it follows the selected worktree.",
                    mount.to
                );
            }
            continue;
        }
        let source = std::path::PathBuf::from(expand(&mount.from))
            .canonicalize()
            // The cause goes into the message itself: API errors render with
            // `to_string()`, which drops anyhow context chains.
            .map_err(|e| {
                anyhow!(
                    "Project mount {} -> {}: cannot open the source: {e}",
                    mount.from,
                    mount.to
                )
            })?;
        if source.starts_with(&original) || original.starts_with(&source) || fixed_in_original {
            bail!(
                "Project mount {} -> {} exposes the original checkout. Edit the mount before selecting a worktree.",
                mount.from,
                mount.to
            );
        }
    }
    let mut resolved = p.clone();
    resolved.dir.clone_from(&w.path);
    resolved.worktree_repository = Some(w.repository.clone().into());
    resolved.temp = false;
    Ok(resolved)
}

/// That a recorded worktree is ready and its path still holds its own checkout: from an empty
/// directory Git reads the repository around it, and through a link any other one.
pub(crate) async fn verify_checkout(w: &super::Worktree) -> Result<()> {
    let id = &w.id;
    if w.phase != WorktreePhase::Ready {
        bail!("worktree {id} is not ready (phase {})", w.phase);
    }
    let checkout = Path::new(&w.path);
    if w.managed && checkout.file_name().and_then(|s| s.to_str()) != Some(&w.name) {
        bail!("managed worktree {id} path does not match its recorded name");
    }
    if checkout.is_symlink() || !checkout.is_dir() {
        bail!("worktree {id} checkout is missing or is not a directory");
    }
    let top = git(checkout, &["rev-parse", "--show-toplevel"]).await?;
    if Path::new(&top).canonicalize()? != checkout.canonicalize()? {
        bail!("worktree checkout no longer has its own Git metadata");
    }
    let repository = Path::new(&w.repository).canonicalize()?;
    let common = git(
        checkout,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await?;
    if Path::new(&common).canonicalize()? != repository {
        bail!("worktree repository identity changed");
    }
    super::validated_metadata_paths(checkout, Some(Path::new(&w.repository))).map(|_| ())
}
/// Only verified daemon cache links may dirty an otherwise completed allocation.
/// Git walks up from a checkout without metadata of its own, so an allocation
/// interrupted before `git worktree add` would otherwise answer with the enclosing
/// (often main) checkout's HEAD and status. Require the checkout to be its own top
/// level with metadata in the recorded repository, and a managed one to be on its
/// initial branch, before reading HEAD and status.
pub(crate) async fn completed_allocation(cfg: &Config, w: &Worktree) -> Result<bool> {
    let checkout = Path::new(&w.path);
    let top = git(checkout, &["rev-parse", "--show-toplevel"]).await?;
    if Path::new(&top).canonicalize()? != checkout.canonicalize()?
        || super::validated_metadata_paths(checkout, Some(Path::new(&w.repository))).is_err()
    {
        return Ok(false);
    }
    if w.managed
        && git(checkout, &["symbolic-ref", "--quiet", "HEAD"])
            .await
            .ok()
            != Some(format!("refs/heads/{}", w.initial_branch))
    {
        return Ok(false);
    }
    let common = git(
        checkout,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await?;
    if Path::new(&common).canonicalize()? != Path::new(&w.repository).canonicalize()? {
        return Ok(false);
    }
    if git(checkout, &["rev-parse", "--verify", "HEAD"]).await? != w.base {
        return Ok(false);
    }
    let project = cfg
        .projects
        .iter()
        .find(|project| project.id == w.project_id)
        .ok_or_else(|| anyhow!("worktree project is missing"))?;
    let status = git(
        checkout,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
    )
    .await?;
    let mut owned = std::collections::HashSet::new();
    for mount in crate::sandbox::cache::relative_mounts(project) {
        let target = expand(&mount.to);
        let expected = crate::sandbox::cache::validate(project, mount)?;
        if std::fs::read_link(checkout.join(&target)).is_ok_and(|actual| actual == expected) {
            owned.insert(std::path::PathBuf::from(target));
        }
    }
    Ok(status
        .split('\0')
        .filter(|entry| !entry.is_empty())
        .all(|entry| {
            entry
                .strip_prefix("?? ")
                .is_some_and(|path| owned.contains(Path::new(path)))
        }))
}

pub(crate) fn validate_config(store: &Store, old: &Config, new: &Config) -> Result<()> {
    use std::collections::HashMap;

    // Worker removal validates the whole candidate. Index cross-references
    // once so sessions and worker-owned worktrees do not multiply scans.
    let mut projects_by_name = HashMap::new();
    let mut projects_by_id = HashMap::new();
    for project in &new.projects {
        projects_by_name
            .entry(project.name.as_str())
            .or_insert(project);
        projects_by_id.entry(project.id.as_str()).or_insert(project);
    }
    let worktree_projects: std::collections::HashSet<_> = store
        .worktrees
        .iter()
        .map(|w| w.project_id.as_str())
        .collect();
    let worktrees: HashMap<_, _> = store
        .worktrees
        .iter()
        .map(|w| ((w.project_id.as_str(), w.id.as_str()), w.phase))
        .collect();
    let mut ids = std::collections::HashSet::new();
    for p in &new.projects {
        if !p.id.is_empty() {
            anyhow::ensure!(crate::storage_id::valid(&p.id), "invalid project identity");
            if !ids.insert(&p.id) {
                bail!("duplicate project identity {}", p.id);
            }
        }
    }
    for p in &old.projects {
        if !p.id.is_empty() && worktree_projects.contains(p.id.as_str()) {
            let retained = projects_by_id.get(p.id.as_str()).ok_or_else(|| {
                anyhow!(
                    "remove project {} worktrees explicitly before removing its identity",
                    p.name
                )
            })?;
            if retained.dir != p.dir {
                bail!("remove project worktrees before changing the original checkout directory");
            }
        }
    }
    for session in &new.sessions {
        if !session.worktree.is_empty() && session.worktree != "main" {
            let p = projects_by_name
                .get(session.project.as_str())
                .ok_or_else(|| anyhow!("unknown worktree project"))?;
            let phase = (!p.id.is_empty())
                .then(|| worktrees.get(&(p.id.as_str(), session.worktree.as_str())))
                .flatten()
                .ok_or_else(|| anyhow!("session {} selects an unknown worktree", session.name))?;
            // Removal claims a record only with no session selecting it and runs its
            // checkout stage outside the session boundary, so a raw config write must not
            // attach a session in that window: the record retires under it.
            if *phase == super::WorktreePhase::Removing {
                bail!(
                    "session {} selects a worktree that is being removed",
                    session.name
                );
            }
        }
    }
    Ok(())
}
