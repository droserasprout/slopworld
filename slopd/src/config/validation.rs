//! Configuration and project invariants. Live-session constraints belong to the runtime adapter.

use std::{
    collections::HashSet,
    path::{Component, Path},
};

use anyhow::{Context, Result, bail};

use super::{Config, ProjectCfg, mount_target};
use crate::shared::briefing;

/// Limit project names to one normal path component.
/// This prevents configuration edits from creating ambiguous project identities or paths that traverse directories.
pub(crate) fn project_name_component(name: &str) -> Result<&str> {
    if name.trim().is_empty() {
        bail!("Project name cannot be empty.");
    }
    if name.bytes().any(|b| matches!(b, b'/' | b'\\' | 0)) || name.chars().any(|c| c.is_control()) {
        bail!(
            "Project names must be one path component. Do not use slashes, control characters, '.' or '..'."
        );
    }

    let mut components = Path::new(name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Ok(name),
        _ => bail!(
            "Project names must be one path component. Do not use slashes, control characters, '.' or '..'."
        ),
    }
}

pub(crate) fn validate_project_names(projects: &[ProjectCfg]) -> Result<()> {
    let mut names = HashSet::new();
    for project in projects {
        if let Err(error) = project_name_component(&project.name) {
            bail!("Project name {:?} is invalid: {error}", project.name);
        }
        if !names.insert(project.name.as_str()) {
            bail!("A project with name {:?} already exists.", project.name);
        }
    }
    Ok(())
}

/// Check whether a session identity can be a path component.
/// Stored identities must also pass the opaque-ID check below.
/// This shared check also protects session records that exist only in daemon memory.
pub(crate) fn state_id_component(state_id: &str) -> Result<&str> {
    if state_id.is_empty()
        || state_id == ".trash"
        || state_id.chars().any(char::is_control)
        || state_id.bytes().any(|b| b == b'/' || b == b'\\')
    {
        bail!("The private-state ID must be one path component.");
    }

    let mut components = Path::new(state_id).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Ok(state_id),
        _ => bail!("The private-state ID must be one path component."),
    }
}

/// Stored identities use the shared opaque format.
/// This check is stricter than the path component check.
/// It prevents manually edited names from becoming persistent state namespaces.
pub(crate) fn validate_state_id(state_id: &str) -> Result<()> {
    state_id_component(state_id)?;
    if !crate::storage_id::valid(state_id) {
        bail!("Use a 16-character lowercase hexadecimal private-state ID.");
    }
    Ok(())
}

pub(crate) fn validate_loaded(cfg: &Config) -> Result<()> {
    let mut host_ids = HashSet::new();
    for host in &cfg.host_terminals {
        if host.id.is_empty() {
            continue;
        }
        anyhow::ensure!(
            crate::storage_id::valid(&host.id),
            "Host shell {:?} has invalid storage ID {:?}.",
            host.name,
            host.id
        );
        anyhow::ensure!(
            host_ids.insert(&host.id),
            "Two host shells use the same storage ID {:?}.",
            host.id
        );
    }
    validate_project_names(&cfg.projects)?;
    for project in &cfg.projects {
        validate_mount_paths(project)?;
        validate_checks(project)?;
        validate_project_instructions(project)?;
    }

    let mut state_ids = HashSet::new();
    for session in &cfg.sessions {
        if let Err(error) = validate_state_id(&session.state_id) {
            bail!(
                "Session {:?} has invalid private-state ID {:?}: {error}",
                session.name,
                session.state_id
            );
        }
        if !state_ids.insert(&session.state_id) {
            bail!(
                "Two sessions use the same private-state ID {:?}.",
                session.state_id
            );
        }
    }
    Ok(())
}

/// Validate host sources and sandbox destinations.
/// Resolve relative destinations from the project's expanded directory.
fn insert_target(
    targets: &mut HashSet<std::path::PathBuf>,
    project: &ProjectCfg,
    target: std::path::PathBuf,
) -> Result<()> {
    if targets.contains(&target) {
        bail!(
            "Two mounts in project {:?} use the same destination {}.",
            project.name,
            target.display()
        );
    }
    targets.insert(target);
    Ok(())
}

/// A hidden path has no source. It must not cover the whole host, the home directory,
/// or the project directory itself.
fn validate_hidden_mount(project: &ProjectCfg, mount: &super::Mount) -> Result<std::path::PathBuf> {
    if !mount.from.trim().is_empty() {
        bail!(
            "A hidden path in project {:?} takes no source; set only the path to hide.",
            project.name
        );
    }
    let raw = super::expand(&mount.to);
    if mount.to.trim().is_empty()
        || raw.chars().any(|c| c.is_control())
        || mount.to.contains(['*', '?', '['])
        || Path::new(&raw)
            .components()
            .any(|c| matches!(c, Component::ParentDir))
    {
        bail!(
            "Set the hidden path for project {:?} to a literal path without control characters, wildcards or '..' components.",
            project.name
        );
    }
    let target = std::path::PathBuf::from(mount_target(project, &mount.to));
    let dir = std::path::PathBuf::from(super::expand(&project.dir));
    let home = dirs::home_dir();
    if !target.is_absolute()
        || target == Path::new("/")
        || home.as_deref() == Some(target.as_path())
        || (!dir.as_os_str().is_empty() && dir.starts_with(&target))
    {
        bail!(
            "Hidden path {:?} in project {:?} would hide the host, the home directory or the project itself.",
            mount.to,
            project.name
        );
    }
    Ok(target)
}

/// Check whether paths exist at launch so configuration can include disconnected disks.
pub(crate) fn validate_mount_paths(project: &ProjectCfg) -> Result<()> {
    let mut targets = HashSet::new();
    let mut relative_cache_targets: Vec<std::path::PathBuf> = Vec::new();
    for mount in &project.mounts {
        if mount.mode == super::MountMode::Hide {
            insert_target(
                &mut targets,
                project,
                validate_hidden_mount(project, mount)?,
            )?;
            continue;
        }
        let cache = mount.mode == super::MountMode::Cache;
        let source = if cache && mount.from.trim().is_empty() {
            crate::sandbox::cache::source(project, mount)?
                .to_string_lossy()
                .into_owned()
        } else {
            super::expand(&mount.from)
        };
        let source_path = Path::new(&source);
        if (!cache && mount.from.trim().is_empty())
            || !source_path.is_absolute()
            || source.chars().any(|c| c.is_control())
            || source_path
                .components()
                .any(|c| matches!(c, Component::ParentDir))
        {
            bail!(
                "Set the mount source for project {:?} to an absolute path without control characters or '..' components.",
                project.name
            );
        }
        if let Some(what) = crate::sandbox::refused(&source) {
            bail!(
                "Mount source {source:?} for project {:?} overlaps a protected location: {what}.",
                project.name,
            );
        }

        let raw_target = super::expand(&mount.to);
        let target_path = Path::new(&raw_target);
        if mount.to.trim().is_empty()
            || raw_target.trim().is_empty()
            || raw_target.chars().any(|c| c.is_control())
            || target_path
                .components()
                .any(|c| matches!(c, Component::ParentDir))
        {
            bail!(
                "Set the mount destination for project {:?} to a path without control characters or '..' components.",
                project.name
            );
        }
        let target_string = mount_target(project, &mount.to);
        let target = Path::new(&target_string);
        if !target.is_absolute() {
            bail!(
                "The mount destination for project {:?} does not resolve to an absolute path.",
                project.name
            );
        }
        if let Some(what) = crate::sandbox::refused(target.to_string_lossy().as_ref()) {
            bail!(
                "Mount destination {:?} for project {:?} overlaps a protected location: {what}.",
                mount.to,
                project.name,
            );
        }
        insert_target(&mut targets, project, target.to_path_buf())?;
        if relative_cache_targets
            .iter()
            .any(|prior| target.starts_with(prior) || prior.starts_with(target))
        {
            bail!("Relative cache destinations cannot overlap another mount destination.");
        }
        if cache && crate::sandbox::cache::relative(mount) {
            if targets.iter().any(|prior| {
                prior.as_path() != target
                    && (target.starts_with(prior) || prior.starts_with(target))
            }) {
                bail!("Relative cache destinations cannot overlap another mount destination.");
            }
            relative_cache_targets.push(target.to_path_buf());
        }
        let primary = std::path::PathBuf::from(super::expand(&project.dir));
        if cache {
            crate::sandbox::cache::validate(project, mount)?;
            if target == primary || target.components().any(|c| c.as_os_str() == ".git") {
                bail!("A cache mount cannot replace the checkout or Git metadata.");
            }
        }
        if primary.starts_with(target) && (target != primary || source_path != primary) {
            bail!(
                "Mount destination {:?} cannot cover the primary directory of project {:?}.",
                mount.to,
                project.name
            );
        }
    }
    refuse_nested_managed_caches(project)
}

/// Nested managed sources would live inside a cache every agent writes, and any check
/// before bwrap mounts by path would race a link swap there.
fn refuse_nested_managed_caches(project: &ProjectCfg) -> Result<()> {
    let managed: Vec<_> = project
        .mounts
        .iter()
        .filter(|mount| {
            mount.mode == super::MountMode::Cache
                && mount.from.trim().is_empty()
                && !crate::sandbox::cache::relative(mount)
        })
        .map(|mount| std::path::PathBuf::from(mount_target(project, &mount.to)))
        .collect();
    for (index, target) in managed.iter().enumerate() {
        if let Some(outer) = managed
            .iter()
            .take(index)
            .find(|prior| target.starts_with(prior) || prior.starts_with(target))
        {
            bail!(
                "Managed cache destinations {} and {} in project {:?} cannot be nested.",
                outer.display(),
                target.display(),
                project.name
            );
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "validation_mount_tests.rs"]
mod mount_tests;

/// Clamp hand-edited oversized intervals so the daemon starts; API writes still refuse them.
pub(crate) fn clamp_loaded_usage_intervals(cfg: &mut Config) {
    let max = crate::config::MAX_USAGE_POLL_SECS;
    let clamp = |field: &str, seconds: &mut u64| {
        if *seconds > max {
            tracing::warn!("usage interval {field} = {seconds} exceeds {max} seconds; using {max}");
            *seconds = max;
        }
    };
    clamp("usage_poll_secs", &mut cfg.daemon.usage_poll_secs);
    for (key, item) in &mut cfg.daemon.usage_items {
        if let Some(seconds) = item.interval_secs.as_mut() {
            clamp(key, seconds);
        }
    }
}

/// Whether clients can present this root token: a header value reads back as text only when it
/// is ASCII without control characters other than tabs (`api::presented_token`), and HTTP trims
/// the whitespace around it.
fn header_carries(token: &str) -> bool {
    token.trim() == token
        && axum::http::HeaderValue::from_str(token).is_ok_and(|value| value.to_str().is_ok())
}

pub(crate) fn validate_config(cfg: &Config) -> Result<()> {
    // Agent and host records share both the sidebar and tmux namespace. Apply the
    // startup invariant to every candidate before any record writer can commit it.
    let mut names = HashSet::new();
    for name in cfg
        .sessions
        .iter()
        .map(|s| &s.name)
        .chain(cfg.host_terminals.iter().map(|s| &s.name))
    {
        anyhow::ensure!(names.insert(name), "duplicate agent/host-shell name {name}");
    }
    anyhow::ensure!(
        !cfg.daemon.token.trim().is_empty(),
        "Set a non-empty [daemon] token. Daemon authentication cannot be disabled."
    );
    anyhow::ensure!(
        header_carries(&cfg.daemon.token),
        "The [daemon] token must be ASCII text that an HTTP header can carry, without spaces around it."
    );
    crate::config::validate_project_names(&cfg.projects)?;
    for project in &cfg.projects {
        crate::config::check_flow_settings(project)?;
    }
    let switch_owners = std::iter::once(("[defaults] allow".to_string(), &cfg.defaults.allow))
        .chain(
            cfg.sessions
                .iter()
                .map(|s| (format!("agent {:?} allow", s.name), &s.allow)),
        );
    for (owner, allow) in switch_owners {
        if let Some(id) = allow
            .keys()
            .find(|id| crate::config::switches::switch(id).is_none())
        {
            anyhow::bail!("{owner} names an unknown sandbox switch {id:?}.");
        }
    }
    for s in &cfg.sessions {
        if !s.profile.is_empty() {
            crate::profiles::check_name(&s.profile)
                .with_context(|| format!("agent {:?} profile {:?}", s.name, s.profile))?;
        }
    }
    let max_poll = crate::config::MAX_USAGE_POLL_SECS;
    for (field, seconds) in std::iter::once(("usage_poll_secs", Some(cfg.daemon.usage_poll_secs)))
        .chain(
            cfg.daemon
                .usage_items
                .iter()
                .map(|(key, item)| (key.as_str(), item.interval_secs)),
        )
    {
        anyhow::ensure!(
            seconds.is_none_or(|seconds| seconds <= max_poll),
            "Set the usage interval for {field} to at most {max_poll} seconds."
        );
    }
    cfg.daemon
        .bind
        .parse::<std::net::SocketAddr>()
        .with_context(|| format!("The daemon bind address {:?} is invalid.", cfg.daemon.bind))?;
    for (field, name) in default_presets(cfg) {
        if name.is_empty() {
            bail!("Set the default {field} to a command preset.");
        }
    }
    for s in &cfg.sessions {
        s.limits.validate()?;
        s.dns.validate(&format!("agent {}", s.name))?;
    }
    for p in &cfg.projects {
        validate_mount_paths(p)?;
        validate_checks(p)?;
        validate_project_instructions(p)?;
    }
    validate_instructions(&cfg.daemon.instructions)?;
    crate::runtime::validate_config(cfg)?;
    Ok(())
}

fn default_presets(cfg: &Config) -> [(&'static str, &str); 2] {
    [
        ("agent", cfg.defaults.agent.trim()),
        ("shell", cfg.defaults.shell.trim()),
    ]
}

/// Require `[defaults] agent` and `shell` to name a command preset (or, for the shell, a
/// runnable shell). With `old`, check only the defaults that change.
///
/// Presets live outside the config, so an accepted default can stop resolving when its user
/// preset file is deleted or fails to load. Unchanged defaults must not block unrelated
/// commits or daemon startup; launches that use them report the missing preset instead.
pub(crate) fn check_default_presets(old: Option<&Config>, new: &Config) -> Result<()> {
    let table = crate::presets::table();
    let before = old.map(default_presets);
    for (field, name) in default_presets(new) {
        let unchanged = before
            .iter()
            .flatten()
            .any(|&(old_field, old_name)| old_field == field && old_name == name);
        if unchanged {
            continue;
        }
        if table.command(name).is_none() && !(field == "shell" && crate::shells::runs(name)) {
            bail!("Command preset {name:?} does not exist.");
        }
    }
    Ok(())
}

/// Check names are unique words, so `slopctl check run --check NAME` and run records name one.
pub(crate) fn validate_checks(project: &ProjectCfg) -> Result<()> {
    let mut names = HashSet::new();
    for check in &project.checks {
        let name = check.name.as_str();
        anyhow::ensure!(
            !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')),
            "Project {:?} has a check named {name:?}; use letters, digits, '-', '_' or '.'.",
            project.name
        );
        anyhow::ensure!(
            names.insert(name),
            "Project {:?} has two checks named {name:?}.",
            project.name
        );
        anyhow::ensure!(
            !check.command.trim().is_empty(),
            "Check {name:?} of project {:?} has no command.",
            project.name
        );
        anyhow::ensure!(
            (1..=86_400).contains(&check.timeout_s),
            "Check {name:?} of project {:?} needs a timeout from 1 to 86400 seconds.",
            project.name
        );
    }
    anyhow::ensure!(
        project.finish_gate.retries <= crate::config::MAX_FINISH_RETRIES,
        "Project {:?} allows at most {} finish gate retries.",
        project.name,
        crate::config::MAX_FINISH_RETRIES
    );
    Ok(())
}

fn validate_instructions(cfg: &super::InstructionsCfg) -> Result<()> {
    for (rule, block) in [
        (briefing::WORKTREES, &cfg.worktrees),
        (briefing::DELEGATION, &cfg.delegation),
        (briefing::BOARD, &cfg.board),
        (briefing::FINISHING, &cfg.finishing),
        (briefing::ASKING, &cfg.asking),
    ] {
        check_briefing_text(&block.text, rule.limit)
            .with_context(|| format!("The {:?} instructions are invalid", rule.title))?;
    }
    Ok(())
}

fn validate_project_instructions(project: &ProjectCfg) -> Result<()> {
    check_briefing_text(&project.instructions, briefing::PROJECT_TEXT_LIMIT)
        .with_context(|| format!("The instructions of project {:?} are invalid", project.name))
}

/// The limits keep a whole briefing within what agent apps read from a hook.
fn check_briefing_text(text: &str, limit: usize) -> Result<()> {
    let length = text.chars().count();
    anyhow::ensure!(
        length <= limit,
        "{length} characters; at most {limit} are allowed."
    );
    anyhow::ensure!(
        !text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t')),
        "control characters other than tabs and line breaks are not allowed."
    );
    Ok(())
}

pub(crate) fn check_project(p: &ProjectCfg) -> Result<()> {
    crate::config::project_name_component(&p.name)?;
    if p.dir.trim().is_empty() {
        bail!("Set a directory for project {:?}.", p.name);
    }
    let dir = super::expand(&p.dir);
    if let Some(what) = crate::sandbox::refused(&dir) {
        bail!(
            "Project {:?} cannot use directory {dir}. The path overlaps a protected location: {what}.",
            p.name
        );
    }
    Ok(())
}

fn check_presets(names: &[String]) -> Result<()> {
    let t = crate::presets::table();
    for name in names {
        if t.sandbox(name).is_none() {
            bail!("Sandbox preset {name:?} does not exist.");
        }
    }
    Ok(())
}

pub(crate) fn check_belongs(cfg: &Config, s: &super::SessionCfg) -> Result<()> {
    if s.project.trim().is_empty() {
        bail!("Choose a project for session {:?}.", s.name);
    }
    let Some(project) = cfg.project(&s.project) else {
        bail!("Project {:?} does not exist.", s.project);
    };
    s.dns.validate(&format!("agent {}", s.name))?;
    check_presets(&s.sandbox)?;
    s.limits.validate()?;
    crate::config::validate_mount_paths(project)?;
    Ok(())
}

#[cfg(test)]
#[path = "validation_tests.rs"]
mod tests;
