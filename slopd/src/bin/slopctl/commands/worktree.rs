//! Worktree argument definitions and requests; the daemon owns checkout mutation policy.

use super::super::format::print_json;
use super::super::http::{Endpoint, request};
use super::board::{Fetch, fetch};
use super::common::encode_component;
use crate::shared::protocol::routes;
use crate::shared::wire::BoardCatalog;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fmt::Write;

#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
pub(crate) enum WorktreeArgs {
    /// List registered worktrees
    List {
        /// Project name
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        project: String,
    },
    /// Allocate a worktree or register an existing checkout
    Create {
        /// Project name
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        project: String,
        /// Name of the worktree and its new branch; generated when omitted
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        name: Option<String>,
        /// Branch or commit to start from; the main checkout's HEAD when omitted
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        base: Option<String>,
        /// Existing checkout to register; absolute, or starting with ~ or $VAR
        #[arg(long, value_parser = checkout_path)]
        path: Option<String>,
    },
    /// Rename a registered worktree (requires worktree management permission)
    Rename {
        /// Project name
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        project: String,
        /// Worktree ID
        id: String,
        /// New name
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        name: String,
    },
    /// Remove worktrees by ID, name or name glob; branches and external files stay unless asked
    #[command(
        after_help = "A managed worktree always loses its checkout; an external checkout is only unregistered unless --delete-files is given.\nQuote globs such as 'agent-*'; they match worktree names in the project, never main.\nEvery target is attempted; the command fails if any removal is refused.\n--delete-files and --force require the root token or SlopWorld control."
    )]
    Remove {
        /// Project name
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        project: String,
        /// Worktree IDs, names, or name globs
        #[arg(required = true, num_args = 1.., value_name = "NAME|ID", value_parser = clap::builder::NonEmptyStringValueParser::new())]
        targets: Vec<String>,
        #[command(flatten)]
        options: RemoveOptions,
    },
    /// Fast-forward the project's branch to a worktree, close its cards and remove it
    #[command(
        after_help = "Land checks readiness first and lists every blocker: uncommitted files in either checkout, a branch that is not a fast-forward (rebase first), open checklist items or a branch that moved since review on linked cards, unfinished tasks, attached sessions, project checks without a passed run on this exact tree (`slopctl check run`), and unsigned commits when the project requires signatures.\nIt never merges, rebases, stashes or pushes. After the fast-forward it comments on each linked card and moves it to the board's done column, deletes ignored files in the worktree, then removes the worktree and its branch. A failed step after the fast-forward keeps the merge; run land again to finish.\nLanding needs the Land permission; --force-checklist, --force-review and --skip-checks need the root token or SlopWorld control."
    )]
    Land {
        /// Project name
        #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        project: String,
        /// Worktree ID or name
        #[arg(value_name = "NAME|ID", value_parser = clap::builder::NonEmptyStringValueParser::new())]
        target: String,
        #[command(flatten)]
        options: LandOptions,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, clap::Args)]
pub(crate) struct LandOptions {
    /// Show blockers, commits and planned steps without changing anything
    #[arg(long)]
    pub dry_run: bool,
    /// Stop the other sessions attached to the worktree; they stay attached, so the
    /// worktree is kept until they are moved or removed
    #[arg(long)]
    pub stop_sessions: bool,
    /// Keep the worktree and its branch after landing
    #[arg(long)]
    pub keep_worktree: bool,
    /// Land although a linked card has unchecked checklist items (root only)
    #[arg(long)]
    pub force_checklist: bool,
    /// Land although the branch moved since a linked card entered review (root only)
    #[arg(long)]
    pub force_review: bool,
    /// Land without passed checks on this tree, recording why on the cards (root only)
    #[arg(long, value_name = "REASON", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    pub skip_checks: Option<String>,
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
        WorktreeArgs::Land {
            project,
            target,
            options,
        } => return land(endpoint, session, json_output, &project, &target, &options),
        WorktreeArgs::List { project } => {
            let url = format!("{}&changes=true", collection(&project));
            let value = request(endpoint, session, "GET", &url, None)?;
            if json_output {
                print_json(&value);
            } else {
                // The cards only annotate the list, so an agent without the board still gets it.
                let boards = fetch(endpoint, session, &Fetch::summaries()).ok();
                let own = value
                    .pointer("/worktrees/0/project_id")
                    .and_then(Value::as_str);
                let cards = cards_by_worktree(boards, own.unwrap_or_default());
                out!("{}", render_worktrees(&value, &cards));
            }
            return Ok(());
        }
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
        out!("{}", render_worktrees(&value, &HashMap::new()));
    }
    Ok(())
}

/// Land one worktree and print the daemon's report. Any blocker or failed step fails the
/// command, so scripts and agents see a refusal as an error.
fn land(
    endpoint: &Endpoint,
    session: &str,
    json_output: bool,
    project: &str,
    target: &str,
    options: &LandOptions,
) -> Result<(), String> {
    let url = routes::WORKTREE_LAND.replace(":id", &encode_component(target));
    let body = json!({"project": project, "dry_run": options.dry_run,
        "keep_worktree": options.keep_worktree, "force_checklist": options.force_checklist,
        "force_review": options.force_review, "stop_sessions": options.stop_sessions,
        "skip_checks_reason": options.skip_checks.clone().unwrap_or_default()});
    let report = request(endpoint, session, "POST", &url, Some(body))?;
    if json_output {
        print_json(&report);
    } else {
        out!("{}", render_land(&report, options.dry_run));
    }
    let failed = report
        .get("steps")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|step| matches!(text(step, "state"), "refused" | "failed"));
    if failed {
        Err(if !landed(&report) {
            format!("{target} was not landed")
        } else {
            format!("{target} was landed, but a step failed; run land again to finish")
        })
    } else {
        Ok(())
    }
}

fn text<'a>(value: &'a Value, field: &str) -> &'a str {
    value.get(field).and_then(Value::as_str).unwrap_or("")
}

fn landed(report: &Value) -> bool {
    report
        .get("landed")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// The commits, then blockers with their fixes, then each step; failed steps show the Git
/// commands they ran.
#[expect(clippy::expect_used, reason = "formatting into a String cannot fail")]
fn render_land(report: &Value, dry_run: bool) -> String {
    let mut out = String::new();
    let list = |field: &str| -> Vec<Value> {
        report
            .get(field)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let short = |sha: &str| sha.chars().take(7).collect::<String>();
    let commits = list("commits");
    if !commits.is_empty() {
        writeln!(
            out,
            "{} → {}  ({}..{})",
            text(report, "target"),
            short(text(report, "to")),
            short(text(report, "from")),
            short(text(report, "to"))
        )
        .expect("writing to a String cannot fail");
        for commit in &commits {
            let signed = if commit.get("signed").and_then(Value::as_bool) == Some(true) {
                "  signed"
            } else {
                ""
            };
            writeln!(
                out,
                "  {}  {}{signed}",
                short(text(commit, "sha")),
                text(commit, "subject")
            )
            .expect("writing to a String cannot fail");
        }
    }
    render_checks(&mut out, report);
    let blockers = list("blockers");
    if !blockers.is_empty() {
        writeln!(out, "Blocked:").expect("writing to a String cannot fail");
        for blocker in &blockers {
            let flag = match text(blocker, "code") {
                "checklist_open" => " (--force-checklist)",
                "attached" => " (--stop-sessions)",
                "checks" => " (--skip-checks REASON)",
                "review_moved" => " (--force-review)",
                _ => "",
            };
            let flag = if blocker.get("overridable").and_then(Value::as_bool) == Some(true) {
                flag
            } else {
                ""
            };
            writeln!(
                out,
                "  {}: {}{flag}",
                text(blocker, "code"),
                text(blocker, "message")
            )
            .expect("writing to a String cannot fail");
        }
    }
    for step in list("steps") {
        let state = text(&step, "state");
        writeln!(
            out,
            "{:<12} {:<8} {}",
            text(&step, "name"),
            state,
            text(&step, "detail")
        )
        .expect("writing to a String cannot fail");
        if state == "failed" {
            render_calls(&mut out, &step);
        }
    }
    if dry_run && blockers.is_empty() {
        writeln!(out, "Dry run: nothing changed.").expect("writing to a String cannot fail");
    } else if landed(report) {
        writeln!(out, "Landed on {}.", text(report, "target"))
            .expect("writing to a String cannot fail");
    }
    out
}

/// One line on the project's checks against the tree: passed with the run that vouches,
/// missing with the newest run's status, or not needed.
#[expect(clippy::expect_used, reason = "formatting into a String cannot fail")]
fn render_checks(out: &mut String, report: &Value) {
    let checks: Vec<String> = report
        .get("checks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|check| {
            let (state, run, status) = (
                text(check, "state"),
                text(check, "run"),
                text(check, "run_status"),
            );
            match (state, run.is_empty()) {
                ("passed", _) => format!("{} passed (run {run})", text(check, "name")),
                ("not_needed", _) => format!("{} not needed", text(check, "name")),
                (_, true) => format!("{} never ran", text(check, "name")),
                (_, false) => format!("{} {status} (run {run})", text(check, "name")),
            }
        })
        .collect();
    if !checks.is_empty() {
        writeln!(out, "Checks: {}", checks.join(", ")).expect("writing to a String cannot fail");
    }
}

/// The Git commands a failed step ran, with their exit codes and stderr tails.
#[expect(clippy::expect_used, reason = "formatting into a String cannot fail")]
fn render_calls(out: &mut String, step: &Value) {
    for call in step
        .get("calls")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let argv: Vec<&str> = call
            .get("argv")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        writeln!(
            out,
            "  $ {}  (in {}, exit {})",
            argv.join(" "),
            text(call, "cwd"),
            call.get("exit").and_then(Value::as_i64).unwrap_or(-1)
        )
        .expect("writing to a String cannot fail");
        let stderr = text(call, "stderr_tail");
        if !stderr.is_empty() {
            writeln!(out, "    {}", stderr.replace('\n', "\n    "))
                .expect("writing to a String cannot fail");
        }
    }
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
fn render_worktrees(value: &Value, cards: &HashMap<String, Vec<String>>) -> String {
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
        if let Some(changes) = w.get("changes").and_then(shown_changes) {
            writeln!(out, "  {changes}").expect("writing to a String cannot fail");
        }
        let linked = w["id"].as_str().and_then(|id| cards.get(id));
        if let Some(keys) = linked {
            writeln!(out, "  cards: {}", keys.join(", ")).expect("writing to a String cannot fail");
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

/// `clean, 3 ahead and 1 behind main`; `None` where Git could not tell.
fn shown_changes(changes: &Value) -> Option<String> {
    let changes = changes.as_object()?;
    let count = |value: Option<&Value>| value.and_then(Value::as_u64).unwrap_or(0);
    let more = if changes.get("truncated") == Some(&Value::Bool(true)) {
        "+"
    } else {
        ""
    };
    let files = match count(changes.get("files")) {
        0 => "clean".to_owned(),
        1 => "1 uncommitted file".to_owned(),
        files => format!("{files}{more} uncommitted files"),
    };
    let Some(drift) = changes.get("drift").filter(|drift| drift.is_object()) else {
        return Some(files);
    };
    Some(format!(
        "{files}, {} ahead and {} behind {}",
        count(drift.get("ahead")),
        count(drift.get("behind")),
        drift["parent"].as_str().unwrap_or("?")
    ))
}

/// The keys of the open cards linked to each worktree ID. Every project's main checkout is
/// `main`, so those links count only on the board of `project`, which has the project's ID.
fn cards_by_worktree(boards: Option<BoardCatalog>, project: &str) -> HashMap<String, Vec<String>> {
    let mut found: HashMap<String, Vec<String>> = HashMap::new();
    let boards = boards.into_iter().flat_map(|catalog| catalog.boards);
    for board in boards.filter(|board| !board.archived) {
        let own = board.id == project;
        let columns = board.columns.iter().filter(|column| column.role != "done");
        for card in columns.flat_map(|column| &column.cards) {
            let links = card.links.iter().filter(|link| link.kind == "worktree");
            for link in links.filter(|link| own || link.target != "main") {
                found
                    .entry(link.target.clone())
                    .or_default()
                    .push(card.key.clone());
            }
        }
    }
    found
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
