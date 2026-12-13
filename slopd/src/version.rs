//! Version stamp policy shared by `build.rs` and its tests.
//!
//! `build.rs` owns running Git and printing Cargo directives; this module owns
//! which source decides the version and which paths a release build watches.

use std::path::{Path, PathBuf};

/// Where a build takes its version from.
#[derive(Debug, PartialEq, Eq)]
pub enum Source {
    /// Packaging named the version through `SLOPWORLD_BUILD_VERSION`.
    Explicit(String),
    /// A release-profile build stamps the tag or commit read from Git.
    Git,
    /// A debug build uses a fixed `<package>-dev` stamp and reads no Git
    /// state, so commits and branch switches do not rebuild the package.
    Development,
}

/// Pick the version source from the explicit override and Cargo's `PROFILE`.
pub fn source(explicit: Option<&str>, profile: &str) -> Source {
    if let Some(version) = explicit
        .map(str::trim)
        .filter(|version| !version.is_empty())
    {
        return Source::Explicit(version.to_owned());
    }
    if profile == "release" {
        Source::Git
    } else {
        Source::Development
    }
}

/// The fixed stamp of a debug build.
pub fn development(fallback: &str) -> String {
    format!("{fallback}-dev")
}

/// The path to hand Cargo for the active branch ref under `git_dir`.
///
/// Cargo treats a missing `rerun-if-changed` path as always stale, so a packed
/// branch ref would rerun the script on every build. Watching the nearest
/// existing directory below `git_dir` (normally `refs/heads`) still notices the
/// ref being written again. Gives `None` rather than watching `git_dir` itself,
/// which every Git operation touches.
pub fn ref_watch_path(git_dir: &Path, path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .take_while(|candidate| *candidate != git_dir && candidate.starts_with(git_dir))
        .find(|candidate| candidate.exists())
        .map(Path::to_path_buf)
}

/// Resolve the version embedded in every SlopWorld binary.
///
/// A release tag is a `vMAJOR.MINOR.PATCH` tag. An ordinary checkout keeps
/// the package version as its base and appends the UTC build date and short commit so builds remain
/// distinguishable. A source tree without Git falls back to Cargo's package version.
pub fn resolve(fallback: &str, tag: Option<&str>, hash: Option<&str>, date: &str) -> String {
    if let Some(tag) = tag
        && let Some(version) = release_version(tag)
    {
        return version.to_owned();
    }
    if let Some(hash) = hash.filter(|hash| !hash.trim().is_empty()) {
        return format!("{fallback}-{date}-{hash}");
    }
    fallback.to_string()
}

fn release_version(tag: &str) -> Option<&str> {
    let version = tag.strip_prefix('v')?;
    let mut components = version.split('.');
    let valid = components.clone().count() == 3
        && components.all(|component| {
            !component.is_empty()
                && component.bytes().all(|byte| byte.is_ascii_digit())
                && (component == "0" || !component.starts_with('0'))
        });
    valid.then_some(version)
}

#[cfg(test)]
#[path = "version_tests.rs"]
mod tests;
