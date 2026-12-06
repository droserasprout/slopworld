//! File-action path containment and terminal holding; execution owns bounded host commands.
//! Clients prepare command templates once; daemon entry points preserve prepared command text.
pub(crate) mod execution;
use crate::config::{ProjectCfg, expand};
use anyhow::{Result, bail};
use std::path::{Component, Path, PathBuf};

pub(crate) fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::RootDir => out.push(Path::new("/")),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(name) => out.push(name),
            Component::Prefix(prefix) => out.push(prefix.as_os_str()),
        }
    }
    out
}

/// Request paths name literal entries chosen in Files: `$`, `~` and whitespace are part
/// of the filename, never configuration expressions.
pub(crate) fn absolute_path(raw: &str) -> Result<PathBuf> {
    if raw.trim().is_empty() {
        bail!("Enter a path for the file action.");
    }
    rooted(Path::new(raw))
}

/// The project directory is a configuration expression and expands like other config paths.
fn project_root(project: &ProjectCfg) -> Result<PathBuf> {
    let dir = expand(&project.dir);
    if dir.trim().is_empty() {
        bail!("Project {:?} has no directory.", project.name);
    }
    rooted(Path::new(&dir))
}

fn rooted(path: &Path) -> Result<PathBuf> {
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    Ok(normalize_path(&path))
}

pub(crate) fn project_action_path(project: &ProjectCfg, raw: &str) -> Result<PathBuf> {
    let root = project_root(project)?;
    let path = absolute_path(raw)?;
    // Resolve existing ancestors as well as the leaf: new-file actions must not follow
    // a directory symlink out of the selected checkout.
    fn resolved(path: &Path) -> Result<PathBuf> {
        match path.canonicalize() {
            Ok(path) => Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if path.is_symlink() {
                    return Err(error.into());
                }
                match (path.parent(), path.file_name()) {
                    (Some(parent), Some(name)) => Ok(resolved(parent)?.join(name)),
                    _ => Ok(path.to_path_buf()),
                }
            }
            Err(error) => Err(error.into()),
        }
    }
    if !resolved(&path)?.starts_with(resolved(&root)?) {
        bail!(
            "File action path must be inside project {:?}.",
            project.name
        );
    }
    Ok(path)
}

fn shell_quote(path: &str) -> String {
    format!("'{}'", path.replace('\'', "'\\''"))
}

pub(crate) fn hold_action_command(command: &str) -> String {
    format!(
        "bash -lc {}",
        shell_quote(&format!("{command}; exec \"${{SHELL:-bash}}\""))
    )
}

#[cfg(test)]
mod tests;
