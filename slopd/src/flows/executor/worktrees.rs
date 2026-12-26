//! `worktree.*` and `checks.run`: the run's project's worktrees through the worktree,
//! landing and checks services, which record `ctx.actor` on their events. Creating,
//! rebasing, removing and checking need the `worktrees` permission; landing also `land`.
//!
//! Refusals are values: a rebase conflict or dirty tree (`RebaseResult`), a land's
//! blockers or a refused selection (`LandResult`), a refused removal (`OpResult`). An
//! unknown worktree in a rebase, or a project without checks, are errors of the script.
use std::path::Path;

use anyhow::{Result, anyhow, bail};
use serde::Deserialize;
use serde_json::Value as Json;

use super::args::decode;
use super::board::Boards;
use super::refs;
use super::{deadline, done, dry, project, require};
use crate::application::Application;
use crate::application::checks::{Checks, StartRequest};
use crate::application::landing::{LandOptions, LandRequest, Lander, Landing};
use crate::application::worktrees::{WorktreeRequest, Worktrees};
use crate::checks::{CheckRun, RunStatus, Trigger};
use crate::config::{BoardAccess, ProjectCfg};
use crate::flows::api::call::Call;
use crate::flows::api::values;
use crate::flows::exec::{Checked, Executed, RunContext};
use crate::flows::store::{Outcome, WaitSpec};
use crate::shared::wire;
use crate::worktrees::{Worktree, WorktreePhase};

pub(super) async fn execute(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    match call.name.as_str() {
        "worktree.get" => get(app, ctx, call).await,
        "worktree.create" => create(app, ctx, call).await,
        "worktree.rebase" => rebase(app, ctx, call).await,
        "worktree.land" => land(app, ctx, call).await,
        "worktree.remove" => remove(app, ctx, call).await,
        "checks.run" => run_checks(app, ctx, call).await,
        _ => Err(anyhow!("unknown call {}", call.name)),
    }
}

// ── Reading ────────────────────────────────────────────────────────────

/// The worktree record `selector` (an ID or a name) names in the run's project.
pub(super) fn record(app: &Application, project: &ProjectCfg, selector: &str) -> Result<Worktree> {
    dry::worktree(selector)?;
    let store = app.workspace.configuration.records.worktrees();
    let id = crate::worktrees::resolution::selected_id(&store, project, selector)?;
    if id.is_empty() || id == "main" {
        bail!("name a worktree; the main checkout is none");
    }
    store
        .worktrees
        .into_iter()
        .find(|worktree| worktree.id == id && worktree.project_id == project.id)
        .ok_or_else(|| anyhow!("no worktree {selector} in project {}", project.name))
}

/// A worktree as a flow reads it: branch and head from Git now, and the cards linking it
/// (none when the run cannot read the board).
async fn value(
    app: &Application,
    ctx: &RunContext,
    worktree: &Worktree,
) -> Result<values::Worktree> {
    let path = Path::new(&worktree.path);
    let ready = worktree.phase == WorktreePhase::Ready;
    let git = async |args: &[&str]| {
        if ready {
            crate::worktrees::git(path, args).await.unwrap_or_default()
        } else {
            String::new()
        }
    };
    let branch = Some(git(&["symbolic-ref", "--quiet", "--short", "HEAD"]).await)
        .filter(|branch| !branch.is_empty())
        .unwrap_or_else(|| worktree.initial_branch.clone());
    let head = git(&["rev-parse", "--verify", "HEAD^{commit}"]).await;
    let cards = match Boards::open(app, ctx, BoardAccess::Read).await {
        Ok(boards) => boards
            .linking(app, ctx, "worktree", &worktree.id)
            .await?
            .iter()
            .map(|place| place.value())
            .collect(),
        Err(_) => Vec::new(),
    };
    Ok(values::Worktree {
        id: worktree.id.clone(),
        name: worktree.name.clone(),
        project: worktree.project_id.clone(),
        branch,
        base: worktree.base.clone(),
        head,
        cards,
    })
}

#[derive(Deserialize)]
struct WorktreeArgs {
    worktree: String,
    #[serde(default)]
    onto: Option<String>,
    expected_head: Option<String>,
    #[serde(default)]
    timeout: Option<String>,
}

async fn get(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: WorktreeArgs = decode(call)?;
    let project = project(app, ctx).await?;
    let worktree = record(app, &project, &args.worktree)?;
    done(value(app, ctx, &worktree).await?)
}

// ── Changes ────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct CreateArgs {
    name: String,
    #[serde(default)]
    base: String,
    #[serde(default)]
    cards: Json,
}

/// The permissions a worktree write needs, checked before its effect (and by a dry run,
/// which then fails where the real call would). Creating with cards also links them,
/// which needs board write access.
pub(super) fn authorize(ctx: &RunContext, call: &Call) -> Result<()> {
    match call.name.as_str() {
        "worktree.create" => {
            require(ctx.permissions.worktrees.allowed(), "worktrees")?;
            let cards = call.args.get("cards").unwrap_or(&Json::Null);
            if !refs::cards(cards)?.is_empty() {
                super::board::require_access(ctx, BoardAccess::Write)?;
            }
            Ok(())
        }
        "worktree.rebase" | "worktree.remove" | "checks.run" => {
            require(ctx.permissions.worktrees.allowed(), "worktrees")
        }
        "worktree.land" => {
            require(ctx.permissions.worktrees.allowed(), "worktrees")?;
            require(ctx.permissions.land.allowed(), "land")
        }
        _ => Ok(()),
    }
}

/// Creates a managed worktree and links the given cards to it. The cards are read first,
/// so an unknown card refuses before anything exists.
async fn create(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: CreateArgs = decode(call)?;
    authorize(ctx, call)?;
    let project = project(app, ctx).await?;
    let references = refs::cards(&args.cards)?;
    let linked = if references.is_empty() {
        None
    } else {
        let boards = Boards::open(app, ctx, BoardAccess::Write).await?;
        let places = boards.cards(app, &references).await?;
        Some((boards, places))
    };
    let request = WorktreeRequest {
        project: project.name.clone(),
        name: args.name,
        base: args.base,
        actor: ctx.actor.clone(),
        ..WorktreeRequest::default()
    };
    let worktree = Worktrees::new(app)
        .create_admitted_worktree(request, || async { Ok(()) })
        .await?;
    if let Some((boards, places)) = linked {
        let edits = places
            .iter()
            .map(|place| wire::BoardEdit {
                action: "link".to_owned(),
                kind: "worktree".to_owned(),
                text: worktree.id.clone(),
                ..place.card_edit()
            })
            .collect::<Vec<_>>();
        boards.apply_all(app, ctx, edits, &mut 0).await?;
    }
    done(value(app, ctx, &worktree).await?)
}

async fn rebase(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: WorktreeArgs = decode(call)?;
    authorize(ctx, call)?;
    dry::worktree(&args.worktree)?;
    let onto = args.onto.unwrap_or_else(|| "main".to_owned());
    let rebased = Worktrees::new(app)
        .rebase_worktree(ctx.project.clone(), args.worktree, onto, ctx.actor.clone())
        .await?;
    done(values::RebaseResult {
        ok: rebased.ok,
        moved: rebased.moved,
        error: rebased.error,
        head: rebased.head,
    })
}

/// Lands as the run: no overrides (those are the root token's), attached sessions stay.
async fn land(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: WorktreeArgs = decode(call)?;
    authorize(ctx, call)?;
    dry::worktree(&args.worktree)?;
    let project = project(app, ctx).await?;
    let request = LandRequest {
        project: project.name,
        selector: args.worktree,
        expected_head: args.expected_head,
        lander: Lander {
            name: ctx.actor.label(),
            root: false,
            overrides: false,
            // Only consulted to stop attached sessions, which a run's land never asks for.
            cap: crate::credentials::Cap::Root,
            actor: ctx.actor.clone(),
        },
        options: LandOptions::default(),
        skip_checks_reason: String::new(),
    };
    let result = match Box::pin(Landing::new(app).land(request, still_granted(app, ctx))).await {
        Ok(report) => values::LandResult {
            ok: report.landed,
            error: refusal(&report),
            head: if report.landed {
                report.to
            } else {
                String::new()
            },
        },
        Err(error) => values::LandResult {
            ok: false,
            error: format!("{error:#}"),
            head: String::new(),
        },
    };
    done(result)
}

/// The run may still act: a land may wait for its turn, and the step's guard is long past
/// by then. Only the engine runs calls, so without one (tests) nothing can end the run.
fn still_granted(
    app: &Application,
    ctx: &RunContext,
) -> impl Fn() -> futures::future::BoxFuture<'static, Result<()>> + Send + Sync + 'static {
    let engine = app.services.flow_engine.get().cloned();
    let run = ctx.run.clone();
    move || {
        let (engine, run) = (engine.clone(), run.clone());
        Box::pin(async move {
            match engine {
                Some(engine) => engine.still_granted(&run).await,
                None => Ok(()),
            }
        })
    }
}

/// Why a land did not happen, or what failed after it: its blockers, else failed steps.
fn refusal(report: &crate::application::landing::LandReport) -> String {
    use crate::application::landing::StepState;
    let mut lines: Vec<String> = report
        .blockers
        .iter()
        .map(|blocker| blocker.message.clone())
        .collect();
    if lines.is_empty() {
        lines = report
            .steps
            .iter()
            .filter(|step| matches!(step.state, StepState::Refused | StepState::Failed))
            .map(|step| format!("{}: {}", step.name, step.detail))
            .collect();
    }
    lines.join("\n")
}

async fn remove(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: WorktreeArgs = decode(call)?;
    authorize(ctx, call)?;
    dry::worktree(&args.worktree)?;
    let project = project(app, ctx).await?;
    let removed = Box::pin(Worktrees::new(app).remove_worktree(
        project.name,
        args.worktree,
        ctx.actor.clone(),
    ))
    .await;
    done(match removed {
        Ok(()) => values::OpResult {
            ok: true,
            error: String::new(),
        },
        Err(error) => values::OpResult {
            ok: false,
            error: format!("{error:#}"),
        },
    })
}

// ── Checks ─────────────────────────────────────────────────────────────

/// Queues the needed checks on the worktree and waits for their verdict. Nothing needed
/// to run is a pass at once.
async fn run_checks(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: WorktreeArgs = decode(call)?;
    authorize(ctx, call)?;
    let deadline = deadline(ctx, args.timeout.as_deref())?;
    let project = project(app, ctx).await?;
    let worktree = record(app, &project, &args.worktree)?;
    let started = Checks::new(app)
        .start(StartRequest {
            project: project.name,
            worktree: worktree.id.clone(),
            check: String::new(),
            trigger: Trigger::Manual,
            only_worktree: None,
            actor: ctx.actor.clone(),
        })
        .await?;
    if started.runs.is_empty() {
        let head = value(app, ctx, &worktree).await?.head;
        return done(values::CheckResult {
            passed: true,
            summary: format!("Checks not needed: {}.", started.not_needed.join(", ")),
            head,
            runs: Vec::new(),
        });
    }
    let runs: Vec<String> = started.runs.iter().map(|run| run.id.clone()).collect();
    Ok(Executed::Wait {
        spec: WaitSpec::Check { runs: runs.clone() },
        deadline_ms: deadline,
        effect: Json::from(runs),
    })
}

/// Re-checks a `Check` wait: ready once every run ended; a run record gone counts failed. A
/// run a daemon stop interrupted gave no verdict: it is queued again, and one that cannot run
/// again ends the wait with an error, never as failed checks.
pub(super) async fn check_runs(
    app: &Application,
    ctx: &RunContext,
    ids: &[String],
) -> Result<Checked> {
    let checks = Checks::new(app);
    let mut runs: Vec<CheckRun> = Vec::new();
    for id in ids {
        let Some(run) = checks.get(id).await else {
            continue;
        };
        if run.status != RunStatus::Interrupted {
            runs.push(run);
            continue;
        }
        // The last read after a timeout may observe a verdict, but must not
        // start another command. Recovery also needs the current grant.
        if ctx.wait_deadline_ms.is_some_and(|at| ctx.now_ms >= at) {
            return Ok(Checked::Pending);
        }
        if let Err(error) = require(ctx.permissions.worktrees.allowed(), "worktrees") {
            return Ok(Checked::Ready(Outcome::Error(error.to_string())));
        }
        match checks
            .requeue(&run, &ctx.actor, ctx.wait_deadline_ms)
            .await?
        {
            Ok(Some(run)) if run.status == RunStatus::Interrupted => return Ok(Checked::Pending),
            Ok(run) => runs.extend(run),
            Err(reason) => {
                return Ok(Checked::Ready(Outcome::Error(format!(
                    "check run {id} was interrupted by a daemon restart and cannot run again: {reason}"
                ))));
            }
        }
    }
    if runs.len() == ids.len() && !runs.iter().all(|run| run.status.is_terminal()) {
        return Ok(Checked::Pending);
    }
    let missing = runs.len() < ids.len();
    let failed: Vec<&CheckRun> = runs
        .iter()
        .filter(|run| run.status != RunStatus::Passed)
        .collect();
    let passed = failed.is_empty() && !missing;
    let summary = if passed {
        String::new()
    } else {
        use crate::application::finish_gate::{failed_summary, failure_output};
        format!(
            "{}{}",
            failed_summary(&failed, missing),
            failure_output(&failed)
        )
    };
    let result = values::CheckResult {
        passed,
        summary,
        head: runs.first().map(|run| run.head.clone()).unwrap_or_default(),
        runs: ids.to_vec(),
    };
    Ok(Checked::Ready(Outcome::Value(serde_json::to_value(
        result,
    )?)))
}

#[cfg(test)]
#[path = "worktrees_tests.rs"]
mod tests;
