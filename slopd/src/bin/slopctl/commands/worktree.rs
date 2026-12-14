//! Worktree argument definitions and requests; the daemon owns checkout mutation policy.

use super::super::format::print_json;
use super::super::http::{Endpoint, request};
use super::common::encode_component;
use crate::shared::protocol::routes;
use serde_json::{Value, json};
use std::fmt::Write;

#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
pub(crate) enum WorktreeArgs {
    /// List registered worktrees
    List {
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        project: String,
    },
    /// Allocate a worktree or register an existing checkout
    Create {
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        project: String,
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        name: Option<String>,
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        base: Option<String>,
        /// Existing checkout to register; absolute, or starting with ~ or $VAR
        #[arg(long, value_parser = checkout_path)]
        path: Option<String>,
    },
    /// Rename a registered worktree (requires worktree management permission)
    Rename {
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        project: String,
        id: String,
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        name: String,
    },
    /// Remove worktrees by ID, name or name glob; branches and external files stay unless asked
    #[command(
        after_help = "A managed worktree always loses its checkout; an external checkout is only unregistered unless --delete-files is given.\nQuote globs such as 'agent-*'; they match worktree names in the project, never main.\nEvery target is attempted; the command fails if any removal is refused.\n--delete-files and --force require the root token."
    )]
    Remove {
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        project: String,
        /// Worktree IDs, names, or name globs
        #[arg(required = true, num_args = 1.., value_name = "NAME|ID", value_parser = clap::builder::NonEmptyStringValueParser::new())]
        targets: Vec<String>,
        #[command(flatten)]
        options: RemoveOptions,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::Args)]
pub(crate) struct RemoveOptions {
    /// Also delete an external checkout's files and Git registration
    #[arg(long)]
    pub delete_files: bool,
    /// Also delete the branch each checkout has checked out
    #[arg(long)]
    pub delete_branch: bool,
    /// Discard local files, worktree locks, and commits no other local branch contains
    #[arg(long)]
    pub force: bool,
}

/// The daemon may run on another host, so relative paths cannot be resolved here.
fn checkout_path(value: &str) -> Result<String, String> {
    if value.starts_with(['/', '~', '$']) {
        Ok(value.to_owned())
    } else {
        Err("use an absolute path; the daemon cannot resolve paths relative to this shell".into())
    }
}

pub(super) fn run(
    endpoint: &Endpoint,
    session: &str,
    json_output: bool,
    args: WorktreeArgs,
) -> Result<(), String> {
    let collection = |project: &str| {
        format!(
            "{}?project={}",
            routes::WORKTREES,
            encode_component(project)
        )
    };
    let (method, url, body) = match args {
        WorktreeArgs::Remove {
            project,
            targets,
            options,
        } => return remove(endpoint, session, json_output, &project, &targets, options),
        WorktreeArgs::List { project } => ("GET", collection(&project), None),
        WorktreeArgs::Create {
            project,
            name,
            base,
            path,
        } => (
            "POST",
            collection(&project),
            Some(
                json!({"project":project,"name":name.unwrap_or_default(),"base":base.unwrap_or_default(),"path":path.unwrap_or_default()}),
            ),
        ),
        WorktreeArgs::Rename { project, id, name } => (
            "PUT",
            format!(
                "{}/{}?project={}",
                routes::WORKTREES,
                encode_component(&id),
                encode_component(&project)
            ),
            Some(json!({"name":name})),
        ),
    };
    let value = request(endpoint, session, method, &url, body)?;
    if json_output {
        print_json(&value);
    } else {
        out!("{}", render_worktrees(&value));
    }
    Ok(())
}

/// One worktree selected for removal: what the daemon resolves, and what the user reads.
struct RemovalTarget {
    selector: String,
    label: String,
}

/// Remove every target, reporting each outcome; any refusal fails the command.
fn remove(
    endpoint: &Endpoint,
    session: &str,
    json_output: bool,
    project: &str,
    targets: &[String],
    options: RemoveOptions,
) -> Result<(), String> {
    let targets = removal_targets(endpoint, session, project, targets)?;
    let mut query = format!("?project={}", encode_component(project));
    for (flag, set) in [
        ("delete_files", options.delete_files),
        ("delete_branch", options.delete_branch),
        ("force", options.force),
    ] {
        if set {
            query.push_str(&format!("&{flag}=true"));
        }
    }
    let (mut removed, mut failed) = (Vec::new(), Vec::new());
    for target in &targets {
        let url = format!(
            "{}/{}{query}",
            routes::WORKTREES,
            encode_component(&target.selector)
        );
        match request(endpoint, session, "DELETE", &url, None) {
            Ok(_) => removed.push(target.label.as_str()),
            Err(error) => failed.push((target.label.as_str(), error)),
        }
    }
    if json_output {
        let failed: Vec<Value> = failed
            .iter()
            .map(|(name, error)| json!({"name": name, "error": error}))
            .collect();
        print_json(&json!({"removed": removed, "failed": failed}));
    } else {
        out!("{}", render_removed(&removed, options));
    }
    match failed.as_slice() {
        [] => Ok(()),
        // A lone target keeps the daemon's refusal as the whole message.
        [(_, error)] if targets.len() == 1 => Err(error.clone()),
        failed => Err(failed.iter().fold(
            format!(
                "{} of {} worktrees were not removed:",
                failed.len(),
                targets.len()
            ),
            |message, (name, error)| format!("{message}\n  {name}: {error}"),
        )),
    }
}

/// Literal targets go to the daemon, which resolves IDs and names. Globs expand here
/// against the project's worktree names, and must each match before anything is removed.
/// Several targets can name one worktree (its name, its ID, a glob), so with more than
/// one target the listing maps each to its row ID and each worktree is removed once.
fn removal_targets(
    endpoint: &Endpoint,
    session: &str,
    project: &str,
    targets: &[String],
) -> Result<Vec<RemovalTarget>, String> {
    let is_glob = |target: &String| target.contains(['*', '?', '[']);
    let listed = if targets.len() > 1 || targets.iter().any(is_glob) {
        listed_worktrees(endpoint, session, project)?
    } else {
        Vec::new()
    };
    let mut seen = std::collections::HashSet::new();
    let mut selected: Vec<RemovalTarget> = Vec::new();
    for target in targets {
        if !is_glob(target) {
            // The daemon still resolves what was typed, and refuses a selector that names
            // no worktree or several; those dedupe only against the same typed text.
            let key = match listed_id(&listed, target) {
                Some(id) => SelectedWorktree::Listed(id.to_owned()),
                None => SelectedWorktree::Unlisted(target.clone()),
            };
            if seen.insert(key) {
                selected.push(RemovalTarget {
                    selector: target.clone(),
                    label: target.clone(),
                });
            }
            continue;
        }
        let matcher = globset::Glob::new(target)
            .map_err(|error| error.to_string())?
            .compile_matcher();
        let mut matched = false;
        for row in &listed {
            if !matcher.is_match(&row.label) {
                continue;
            }
            matched = true;
            if seen.insert(SelectedWorktree::Listed(row.selector.clone())) {
                selected.push(RemovalTarget {
                    selector: row.selector.clone(),
                    label: row.label.clone(),
                });
            }
        }
        if !matched {
            return Err(format!("no worktree in project {project} matches {target}"));
        }
    }
    Ok(selected)
}

/// What a removal target selected, for removing each worktree once.
#[derive(PartialEq, Eq, Hash)]
enum SelectedWorktree {
    /// The ID of the one listed worktree the target names.
    Listed(String),
    /// A literal the listing cannot settle: unknown, `main`, or ambiguous.
    Unlisted(String),
}

/// The ID of the one listed worktree whose ID or name is `target`.
fn listed_id<'a>(listed: &'a [RemovalTarget], target: &str) -> Option<&'a str> {
    let mut rows = listed
        .iter()
        .filter(|row| row.selector == target || row.label == target);
    match (rows.next(), rows.next()) {
        (Some(row), None) => Some(&row.selector),
        _ => None,
    }
}

/// The project's removable worktrees; the main checkout is never one.
fn listed_worktrees(
    endpoint: &Endpoint,
    session: &str,
    project: &str,
) -> Result<Vec<RemovalTarget>, String> {
    let url = format!(
        "{}?project={}",
        routes::WORKTREES,
        encode_component(project)
    );
    let value = request(endpoint, session, "GET", &url, None)?;
    let field = |row: &Value, name: &str| {
        row.get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    Ok(value
        .get("worktrees")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|row| RemovalTarget {
            selector: field(row, "id"),
            label: field(row, "name"),
        })
        .filter(|row| !row.selector.is_empty() && row.selector != "main")
        .collect())
}

#[expect(clippy::expect_used, reason = "formatting into a String cannot fail")]
fn render_removed(removed: &[&str], options: RemoveOptions) -> String {
    let mut out = String::new();
    for name in removed {
        writeln!(out, "Removed {name}.").expect("writing to a String cannot fail");
    }
    if !removed.is_empty() {
        let kept = match (options.delete_branch, options.delete_files) {
            (false, false) => "Branches and external checkout files retained.",
            (false, true) => "Branches retained.",
            (true, _) => return out,
        };
        writeln!(out, "{kept}").expect("writing to a String cannot fail");
    }
    out
}

#[expect(clippy::expect_used, reason = "formatting into a String cannot fail")]
fn render_worktrees(value: &Value) -> String {
    let mut out = String::new();
    let rows: Vec<&Value> = value
        .get("worktrees")
        .and_then(Value::as_array)
        .map(|v| v.iter().collect())
        .unwrap_or_else(|| vec![value]);
    for w in rows {
        writeln!(
            out,
            "{}  {}  {}\n  {}",
            w.get("id").and_then(Value::as_str).unwrap_or(""),
            w.get("name").and_then(Value::as_str).unwrap_or(""),
            shown_branch(w),
            w.get("path").and_then(Value::as_str).unwrap_or("")
        )
        .expect("writing to a String cannot fail");
        if let Some(error) = w
            .get("error")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            writeln!(out, "  {error}").expect("writing to a String cannot fail");
        }
        if let Some(attachments) = w
            .get("attachments")
            .and_then(Value::as_array)
            .filter(|v| !v.is_empty())
        {
            writeln!(
                out,
                "  attached: {}",
                attachments
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
            .expect("writing to a String cannot fail");
        }
    }
    out
}

/// Mutation replies leave `branch` empty and carry `initial_branch`.
fn shown_branch(w: &Value) -> &str {
    let field = |name: &str| w.get(name).and_then(Value::as_str).unwrap_or("");
    match (field("branch"), field("head")) {
        ("", "") => field("initial_branch"),
        (branch, _) => branch,
    }
}

#[cfg(test)]
#[path = "worktree_tests.rs"]
mod tests;
