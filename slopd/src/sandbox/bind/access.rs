//! Access rules over the bound host: hide, protect or re-expose paths, narrowest path last.
//!
//! The launch binds the whole host writable. Each rule names one existing path, resolved
//! to its real location so a symlinked `~/.ssh` hides its target. bwrap applies mounts in
//! argument order, so rules sort by depth: a narrower rule always lands on top of a wider
//! one. For the same path, the later rule wins (global, then app, then agent presets).

use std::path::{Component, Path, PathBuf};

#[cfg(test)]
use crate::config::ProjectCfg;
use crate::config::{Config, expand};
use crate::presets::SandboxPreset;
use crate::sandbox::ResolvedMount;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    Hide,
    Ro,
    Rw,
    Dev,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Rule {
    pub(crate) path: PathBuf,
    pub(crate) access: Access,
    /// Hidden files are covered by an empty file; directories by an empty tmpfs.
    pub(crate) dir: bool,
}

/// Paths in the order a rule should take effect, before resolution.
pub(super) struct Requested<'a> {
    pub(super) other_projects: &'a [PathBuf],
    pub(super) presets: &'a [&'a SandboxPreset],
    pub(super) ro: &'a [String],
    pub(super) rw: &'a [String],
    pub(super) dev: &'a [String],
    pub(super) environment: &'a crate::desktop::Environment,
}

pub(super) fn rules(requested: &Requested<'_>) -> Vec<Rule> {
    let mut ordered: Vec<(PathBuf, Access)> = Vec::new();
    for path in requested.other_projects {
        ordered.push((path.clone(), Access::Hide));
    }
    // Hides come per preset so a later preset can re-expose an earlier one's path.
    // The bind lists are already validated, expanded and filtered by policy::paths.
    for preset in requested.presets {
        for raw in &preset.hide {
            for path in crate::sandbox::paths::expand_bind_paths(raw, requested.environment) {
                if Path::new(&path).is_absolute() {
                    ordered.push((PathBuf::from(path), Access::Hide));
                }
            }
        }
    }
    for (paths, access) in [
        (requested.ro, Access::Ro),
        (requested.rw, Access::Rw),
        (requested.dev, Access::Dev),
    ] {
        ordered.extend(paths.iter().map(|path| (PathBuf::from(path), access)));
    }
    resolve(ordered)
}

/// Resolve to real paths, keep the last rule per path, sort by depth. Missing paths are
/// dropped: nothing hides them, so they need no rule.
fn resolve(ordered: Vec<(PathBuf, Access)>) -> Vec<Rule> {
    let mut out: Vec<Rule> = Vec::new();
    for (path, access) in ordered {
        let Ok(real) = std::fs::canonicalize(&path) else {
            continue;
        };
        let dir = real.is_dir();
        out.retain(|rule| rule.path != real);
        out.push(Rule {
            path: real,
            access,
            dir,
        });
    }
    // Stable: equal depths keep their order, which no longer matters once paths are unique.
    out.sort_by_key(|rule| rule.path.components().count());
    // A rule inside a directory that already has the same access changes nothing; mounting it
    // anyway would pin its inode, which breaks a socket its service later replaces.
    let mut kept: Vec<Rule> = Vec::new();
    for rule in out {
        let enclosing = kept
            .iter()
            .filter(|outer| outer.dir && rule.path.starts_with(&outer.path))
            .max_by_key(|outer| outer.path.components().count());
        if enclosing.is_some_and(|outer| outer.access == rule.access) {
            continue;
        }
        kept.push(rule);
    }
    kept
}

/// Every configured project's checkout and worktrees, except the agent's own directory
/// and anything inside it. Project mounts apply later and can re-expose one.
///
/// Registered worktrees come from the worktree store: a checkout added with "Add existing
/// checkout" keeps its own path outside the project's managed worktree root, and its Git
/// directory may lie outside the project directory too. Only other projects' worktrees
/// are hidden this way; the agent's own project keeps its checkouts visible.
///
/// Projects can share one repository (sibling directories of a monorepo, or a project
/// inside a larger checkout), so another project's record may name the agent's own Git
/// directory. That directory is never hidden: a primary checkout gets no metadata mount
/// that would bring it back.
pub(super) fn other_projects(
    cfg: &Config,
    worktrees: &crate::worktrees::Store,
    own_project: &str,
    own_repository: Option<&Path>,
    mounts: &[ResolvedMount],
) -> Vec<PathBuf> {
    let own = Path::new(mounts.first().map_or("/", |m| m.host_dir.as_str()));
    let own_git = own_repository
        .map(Path::to_path_buf)
        .or_else(|| enclosing_git_dir(own));
    let mut out = Vec::new();
    let mut hide = |path: PathBuf| {
        if path.is_absolute() && !path.starts_with(own) && !out.contains(&path) {
            out.push(path);
        }
    };
    for project in &cfg.projects {
        if project.temp {
            // Temporary projects live under /tmp, which the sandbox replaces.
            continue;
        }
        let checkout = expand(&project.dir);
        if checkout.is_empty() {
            continue;
        }
        hide(PathBuf::from(&checkout));
        hide(crate::worktrees::project_root(project));
    }
    for worktree in &worktrees.worktrees {
        if !own_project.is_empty() && worktree.project_id == own_project {
            continue;
        }
        // Temporary projects live under /tmp, which the sandbox replaces.
        let temp = cfg
            .projects
            .iter()
            .any(|project| project.id == worktree.project_id && project.temp);
        if temp {
            continue;
        }
        let relocated = worktree.relocation.as_ref().map(|r| r.destination.as_str());
        let repository = Some(worktree.repository.as_str())
            .filter(|repository| own_git.as_deref() != Some(Path::new(repository)));
        for path in [Some(worktree.path.as_str()), repository, relocated]
            .into_iter()
            .flatten()
            .filter(|path| !path.is_empty())
        {
            hide(PathBuf::from(path));
        }
    }
    out
}

/// The Git directory of the primary checkout that contains `own`: the nearest `.git` at
/// or above it, canonical like the worktree store's records. Only a real directory
/// counts; a `.git` file or link ends the search, so a planted link cannot name another
/// project's repository.
fn enclosing_git_dir(own: &Path) -> Option<PathBuf> {
    let own = std::fs::canonicalize(own).unwrap_or_else(|_| own.to_path_buf());
    for dir in own.ancestors() {
        let dot = dir.join(".git");
        match std::fs::symlink_metadata(&dot) {
            Ok(metadata) if metadata.is_dir() => return Some(dot),
            Ok(_) => return None,
            Err(_) => {}
        }
    }
    None
}

/// The daemon's own state, hidden after every other host bind so nothing re-exposes it.
/// A path inside an already hidden directory is skipped: hiding it again would leave an
/// empty placeholder that names it.
pub(super) fn protected() -> Vec<Rule> {
    let rules = resolve(
        crate::sandbox::paths::protected_paths()
            .into_iter()
            .map(|(_, path)| (path, Access::Hide))
            .collect(),
    );
    let mut out: Vec<Rule> = Vec::new();
    for rule in rules {
        if !out
            .iter()
            .any(|outer| outer.dir && rule.path.starts_with(&outer.path))
        {
            out.push(rule);
        }
    }
    out
}

pub(super) fn push(args: &mut Vec<String>, rule: &Rule, empty_file: &str) {
    let path = rule.path.to_string_lossy().into_owned();
    match (rule.access, rule.dir) {
        (Access::Hide, true) => {
            args.extend(["--perms", "0700", "--tmpfs"].map(String::from));
            args.push(path);
        }
        // /dev/null would fail with EACCES: the host bind is nodev.
        (Access::Hide, false) => {
            args.extend(["--ro-bind".into(), empty_file.into(), path]);
        }
        (Access::Ro, _) => args.extend(["--ro-bind".into(), path.clone(), path]),
        (Access::Rw, _) => args.extend(["--bind".into(), path.clone(), path]),
        (Access::Dev, _) => args.extend(["--dev-bind".into(), path.clone(), path]),
    }
}

/// Whether a path lies strictly below `parent`.
pub(super) fn below(path: &Path, parent: &str) -> bool {
    path != Path::new(parent)
        && path.starts_with(parent)
        && !path
            .components()
            .any(|component| component == Component::ParentDir)
}

#[cfg(test)]
#[path = "access_tests.rs"]
mod tests;
