//! Land a worktree in one gated step: fast-forward the original checkout's branch to the
//! worktree's HEAD, record it on the linked cards, then remove the worktree and its branch.
//!
//! Stages: prepare (select the record), observe (Git, board, sessions and tasks, with no
//! session boundary or worktree gate held), validate (collect every blocker), commit (the
//! fast-forward, which rechecks the commits it depends on), publish, board, clean up.
//! The `landing` mutex makes it one lander at a time; it is taken with neither guard held,
//! and removal takes them itself. A rerun recognizes a recorded fast-forward and goes on
//! with the board and cleanup. A failure after the fast-forward never
//! rolls Git back; the report says which step failed.
//! `worktrees/land.rs` owns the Git commands, `boards/landing.rs` the card reads and
//! records, `worktrees.rs` the removal.
use crate::application::Application;
use crate::application::boards::LandingCard;
use crate::config::{ProjectCfg, expand};
use crate::worktrees::land::{self, GitCall, GitLog, LandCommit, Observation, PATH_LIMIT};
use crate::worktrees::{LandedTip, Worktree, WorktreePhase};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Who lands. Stopping attached sessions needs lifecycle access to each, checked against `cap`.
#[derive(Clone, Debug)]
pub(crate) struct Lander {
    /// The agent's session name, or `host`; cards record it as the author.
    pub name: String,
    /// The user, who sits in no checkout. An agent never lands the one it is attached to.
    pub root: bool,
    /// May land past an open checklist, a moved review or missing checks: the user, or an
    /// agent with SlopWorld control.
    pub overrides: bool,
    pub cap: crate::credentials::Cap,
    /// Who lands, resolved at admission; flow events and board edits record it.
    pub actor: crate::flows::events::Actor,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LandOptions {
    pub dry_run: bool,
    pub stop_sessions: bool,
    pub keep_worktree: bool,
    pub force_checklist: bool,
    pub force_review: bool,
    /// Land without passing checks; root only, with `skip_checks_reason`.
    pub skip_checks: bool,
}

pub(crate) struct LandRequest {
    pub project: String,
    pub selector: String,
    /// A reviewed commit that must be the exact tip we fast-forward to.
    pub expected_head: Option<String>,
    pub lander: Lander,
    pub options: LandOptions,
    /// Why checks were skipped; recorded on the cards. Non-empty sets `skip_checks`.
    pub skip_checks_reason: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct LandReport {
    pub landed: bool,
    pub target: String,
    pub from: String,
    pub to: String,
    pub commits: Vec<LandCommit>,
    pub blockers: Vec<Blocker>,
    pub steps: Vec<Step>,
    pub checks: Vec<crate::checks::Verdict>,
}

impl LandReport {
    fn step(&mut self, name: &str, state: StepState, detail: impl Into<String>) {
        self.traced(name, state, detail, Vec::new());
    }

    /// A step with the Git calls it ran.
    fn traced(
        &mut self,
        name: &str,
        state: StepState,
        detail: impl Into<String>,
        calls: Vec<GitCall>,
    ) {
        self.steps.push(Step {
            name: name.into(),
            state,
            detail: detail.into(),
            calls,
        });
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Blocker {
    pub code: &'static str,
    pub message: String,
    pub overridable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepState {
    Planned,
    Ok,
    Skipped,
    Refused,
    Failed,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Step {
    pub name: String,
    pub state: StepState,
    pub detail: String,
    pub calls: Vec<GitCall>,
}

/// The worktree and the checkout it lands on, as selected under no guard.
struct Selected {
    project: ProjectCfg,
    worktree: Worktree,
    checkout: PathBuf,
}

/// Everything readiness judges, read before any change.
struct Readiness {
    worktree: Worktree,
    git: Observation,
    cards: Vec<LandingCard>,
    attached: Vec<String>,
    /// Attached sessions other than the lander that the lander may stop.
    stoppable: Vec<String>,
    /// Attached sessions that hold an unfinished task; they are never stopped.
    busy: Vec<String>,
    /// Unfinished tasks linked to the cards or held by an attached session: (id, line).
    tasks: Vec<(String, String)>,
    /// Cards whose reviewed head is not the tip: (key, commits since, or None if rewritten).
    moved: Vec<(String, Option<u32>)>,
    /// The project's checks against the tip's tree; empty when land requires none.
    checks: Vec<crate::checks::Verdict>,
    /// The project requires a signature header on every landed commit.
    require_signed: bool,
}

impl Readiness {
    /// A previous land fast-forwarded this exact tip onto this target.
    fn already_landed(&self) -> bool {
        self.git.contained
            && self.worktree.landed.as_ref().is_some_and(|landed| {
                landed.tip == self.git.tip
                    && self
                        .git
                        .target
                        .as_ref()
                        .is_some_and(|target| target.reference == landed.target)
            })
    }

    fn cleanup(&self, options: LandOptions) -> bool {
        !options.keep_worktree && self.worktree.managed
    }

    /// The attached sessions other than the lander; root counts every one.
    fn others(&self, lander: &Lander) -> Vec<String> {
        self.attached
            .iter()
            .filter(|name| lander.root || **name != lander.name)
            .cloned()
            .collect()
    }

    /// `--stop-sessions` applies: the worktree would be removed and sessions use it.
    fn stops(&self, options: LandOptions, lander: &Lander) -> Vec<String> {
        if options.stop_sessions && self.cleanup(options) {
            self.others(lander)
        } else {
            Vec::new()
        }
    }

    fn target_name(&self) -> &str {
        self.git.target.as_ref().map_or("", |t| t.name.as_str())
    }

    /// Every blocker, not only the first, so the caller can fix them all at once.
    fn blockers(&self, options: LandOptions, lander: &Lander) -> Vec<Blocker> {
        let mut found = Vec::new();
        self.worktree_blockers(options, &mut found);
        self.target_blockers(&mut found);
        if !self.already_landed() {
            self.review_blockers(lander.overrides, &mut found);
        }
        for (_, line) in &self.tasks {
            block(&mut found, "task_running", line.clone(), false);
        }
        self.session_blockers(options, lander, &mut found);
        found
    }

    fn worktree_blockers(&self, options: LandOptions, found: &mut Vec<Blocker>) {
        let cleanup = self.cleanup(options);
        if self.worktree.phase != WorktreePhase::Ready {
            let message = format!(
                "The worktree is {}. {}",
                self.worktree.phase, self.worktree.error
            );
            block(found, "not_ready", message.trim().to_owned(), false);
        }
        if !self.git.dirty.0.is_empty() && (cleanup || !self.already_landed()) {
            block(
                found,
                "dirty",
                format!(
                    "The worktree has uncommitted changes: {}. Commit or discard them first.",
                    paths(&self.git.dirty)
                ),
                false,
            );
        }
        if self.git.branch.is_none() && cleanup {
            block(
                found,
                "detached",
                "The worktree has no branch checked out, so there is no branch to delete.".into(),
                false,
            );
        }
    }

    fn target_blockers(&self, found: &mut Vec<Blocker>) {
        let target = self.target_name();
        if self.git.target.is_none() {
            block(
                found,
                "target_detached",
                "The project's checkout has no branch checked out, so there is nothing to land on."
                    .into(),
                false,
            );
            return;
        }
        if self.already_landed() {
            return;
        }
        if self.git.contained {
            block(
                found,
                "nothing_to_land",
                format!("The worktree has no commits that {target} lacks."),
                false,
            );
            return;
        }
        if !self.git.fast_forward {
            block(
                found,
                "not_fast_forward",
                format!(
                    "{target} has {} commit{} the worktree lacks. Rebase onto {target} first.",
                    self.git.behind,
                    plural(self.git.behind)
                ),
                false,
            );
        }
        if let Some(path) = &self.git.target_elsewhere {
            block(
                found,
                "target_elsewhere",
                format!("{target} is also checked out in {path}."),
                false,
            );
        }
        if !self.git.target_dirty.0.is_empty() {
            block(
                found,
                "target_dirty",
                format!(
                    "The project's checkout has uncommitted or untracked files: {}. \
                     Commit or remove them yourself; land never stashes.",
                    paths(&self.git.target_dirty)
                ),
                false,
            );
        }
    }

    /// Only an administrative lander `overrides` these; the handler refuses the flags for
    /// anyone else.
    fn review_blockers(&self, overrides: bool, found: &mut Vec<Blocker>) {
        self.check_blockers(overrides, found);
        for card in self.cards.iter().filter(|c| !c.open_items.is_empty()) {
            block(
                found,
                "checklist_open",
                format!(
                    "{} has {} unchecked item{}: {}",
                    card.key,
                    card.open_items.len(),
                    plural(card.open_items.len()),
                    card.open_items.join("; ")
                ),
                overrides,
            );
        }
        for (key, since) in &self.moved {
            let message = match since {
                Some(count) => format!(
                    "The branch moved since {key} entered review ({count} new commit{}). \
                     Review it again: move the card out of review and back.",
                    plural(*count)
                ),
                None => format!(
                    "The branch was rewritten since {key} entered review. Review it again: \
                     move the card out of review and back."
                ),
            };
            block(found, "review_moved", message, overrides);
        }
    }

    /// Missing checks can be overridden with a reason; unsigned commits cannot.
    fn check_blockers(&self, overrides: bool, found: &mut Vec<Blocker>) {
        let missing: Vec<&str> = self
            .checks
            .iter()
            .filter(|verdict| verdict.state == crate::checks::CheckState::Missing)
            .map(|verdict| verdict.name.as_str())
            .collect();
        if !missing.is_empty() {
            block(
                found,
                "checks",
                format!(
                    "No passed run on this tree for: {}. Run `slopctl check run --worktree {}` and land when they pass.",
                    missing.join(", "),
                    self.worktree.name
                ),
                overrides,
            );
        }
        if !self.require_signed || self.git.target.is_none() || self.git.contained {
            return;
        }
        let unsigned: Vec<&str> = self
            .git
            .commits
            .iter()
            .filter(|commit| !commit.signed)
            .map(|commit| short(&commit.sha))
            .collect();
        let unseen = usize::try_from(self.git.ahead).unwrap_or(usize::MAX) > self.git.commits.len();
        if !unsigned.is_empty() || unseen {
            let message = if unseen {
                format!(
                    "The project requires signed commits, and the branch has more than {} commits to inspect.",
                    land::COMMIT_LIMIT
                )
            } else {
                format!(
                    "The project requires signed commits; these have no signature: {}.",
                    unsigned.join(", ")
                )
            };
            block(found, "unsigned", message, false);
        }
    }

    /// Sessions only matter while the land still changes the worktree.
    fn session_blockers(&self, options: LandOptions, lander: &Lander, found: &mut Vec<Blocker>) {
        let cleanup = self.cleanup(options);
        if !cleanup && self.already_landed() {
            return;
        }
        if !lander.root && self.attached.contains(&lander.name) {
            block(
                found,
                "attached",
                "You are attached to this worktree; an agent cannot land its own checkout.".into(),
                false,
            );
        }
        let others = self.others(lander);
        if others.is_empty() || !cleanup {
            return;
        }
        // Stoppable only when the lander may stop every one and none is mid-task.
        let stoppable = others
            .iter()
            .all(|name| self.stoppable.contains(name) && !self.busy.contains(name));
        let hint = if stoppable {
            " Stopped sessions stay attached, so --stop-sessions lands and keeps the worktree."
        } else {
            ""
        };
        block(
            found,
            "attached",
            format!(
                "Sessions use the worktree: {}. Move or remove them first.{hint}",
                others.join(", ")
            ),
            stoppable,
        );
    }
}

fn block(found: &mut Vec<Blocker>, code: &'static str, message: String, overridable: bool) {
    found.push(Blocker {
        code,
        message,
        overridable,
    });
}

/// Whether the request's flags let a blocker through.
fn overridden(blocker: &Blocker, options: LandOptions) -> bool {
    blocker.overridable
        && match blocker.code {
            "checklist_open" => options.force_checklist,
            "review_moved" => options.force_review,
            "attached" => options.stop_sessions,
            "checks" => options.skip_checks,
            _ => false,
        }
}

fn paths((paths, more): &(Vec<String>, bool)) -> String {
    let mut text = paths.join(", ");
    if *more {
        text.push_str(&format!(" and more (first {PATH_LIMIT} shown)"));
    }
    text
}

fn plural<T: Copy + PartialEq + From<u8>>(count: T) -> &'static str {
    if count == T::from(1) { "" } else { "s" }
}

/// What the checks said, for the cards: the passed runs, or why they were skipped.
fn checks_line(readiness: &Readiness, request: &LandRequest) -> String {
    let passed: Vec<String> = readiness
        .checks
        .iter()
        .filter(|verdict| verdict.state == crate::checks::CheckState::Passed)
        .map(|verdict| format!("{} (run {})", verdict.name, verdict.run))
        .collect();
    let mut line = String::new();
    if !passed.is_empty() {
        line.push_str(&format!(" Checks passed: {}.", passed.join(", ")));
    }
    if request.options.skip_checks
        && readiness
            .checks
            .iter()
            .any(|verdict| verdict.state == crate::checks::CheckState::Missing)
    {
        line.push_str(&format!(" Skipped checks: {}.", request.skip_checks_reason));
    }
    line
}

fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

pub(crate) struct Landing {
    app: Application,
}

impl Landing {
    pub(crate) fn new(app: &Application) -> Self {
        Self { app: app.clone() }
    }

    /// Owned: a dropped request cannot stop the merge or the removal half-way.
    /// `admit` rechecks the requester: once this land has its turn, as the last thing before
    /// the merge, and before the removal claims its record. A land may wait long for its turn.
    pub(crate) async fn land<A, F>(&self, request: LandRequest, admit: A) -> Result<LandReport>
    where
        A: Fn() -> F + Send + Sync + 'static,
        F: std::future::Future<Output = Result<()>> + Send,
    {
        let landing = Self {
            app: self.app.clone(),
        };
        Box::pin(
            self.app
                .sessions
                .owned_staged_operation(async move { landing.run(request, admit).await }),
        )
        .await
    }

    async fn run<A, F>(&self, request: LandRequest, admit: A) -> Result<LandReport>
    where
        A: Fn() -> F + Send + Sync + 'static,
        F: std::future::Future<Output = Result<()>> + Send,
    {
        let state = &self.app.workspace.worktrees;
        let _landing = state.landing.lock().await;
        let options = request.options;
        let (selected, _occupied) = self
            .app
            .sessions
            .session_read_operation(async {
                admit().await?;
                let _mutation = state.mutation.lock().await;
                let selected = self.select(&request.project, &request.selector).await?;
                let occupied = state.occupy(&selected.worktree.id);
                anyhow::Ok((selected, occupied))
            })
            .await?;
        let mut report = LandReport::default();
        let mut log = GitLog::default();

        // Observe and validate.
        let Some(readiness) = self.check(&mut report, &mut log, &selected, &request).await else {
            return Ok(report);
        };
        if options.dry_run {
            Self::plan(&mut report, &readiness, &selected, &request);
            return Ok(report);
        }

        // Commit: the fast-forward, unless an earlier land got that far.
        let merged = self
            .merge(&mut report, &mut log, &readiness, &selected, &admit)
            .await?;
        let Some(merged) = merged else {
            return Ok(report);
        };
        report.landed = true;

        // Record the successful merge before the board and cleanup. Without that
        // evidence a contained tip cannot safely resume land.
        if merged
            && let Err(error) = self
                .record_fast_forward(&selected, &readiness.git, &request.lander)
                .await
        {
            report.step(
                "record",
                StepState::Failed,
                format!("Could not save the fast-forward record: {error:#}. Resolve the cards and remove the worktree manually."),
            );
            crate::application::projects::publish(&self.app).await;
            return Ok(report);
        }
        // Publish, then the board before cleanup, so the record survives a failed removal.
        crate::application::projects::publish(&self.app).await;
        self.record_on_board(&mut report, &readiness, &request, merged)
            .await;

        // Clean up: stop sessions as asked, then sweep and remove a worktree nobody uses.
        let stops = readiness.stops(options, &request.lander);
        if !stops.is_empty() {
            self.stop_sessions(&mut report, &request.lander, stops)
                .await;
        }
        if !readiness.cleanup(options) {
            let why = if options.keep_worktree {
                "kept as asked"
            } else {
                "an external checkout keeps its files; remove it with `slopctl worktree remove`"
            };
            report.step("sweep", StepState::Skipped, why);
            report.step("remove", StepState::Skipped, why);
            return Ok(report);
        }
        self.clean_up(
            &mut report,
            &readiness,
            selected,
            request.lander.actor.clone(),
            admit,
        )
        .await;
        Ok(report)
    }

    /// Persist the receipt under the usual catalog guards, updating the current
    /// record so another worktree's changes cannot be overwritten.
    /// Then appends `worktree.landed`, attributed to the lander, still under the mutation
    /// guard: a removal waiting on it cannot append `worktree.removed` first.
    async fn record_fast_forward(
        &self,
        selected: &Selected,
        git: &Observation,
        lander: &Lander,
    ) -> Result<()> {
        let target = git.target.as_ref().context("no target branch")?;
        self.app
            .sessions
            .session_read_operation(async {
                let _mutation = self.app.workspace.worktrees.mutation.lock().await;
                let configuration = &self.app.workspace.configuration;
                let mut store = configuration.records.worktrees();
                let worktree = store
                    .worktrees
                    .iter_mut()
                    .find(|tree| {
                        tree.id == selected.worktree.id && tree.project_id == selected.project.id
                    })
                    .context("the landed worktree's record is gone")?;
                ensure!(
                    worktree.phase == WorktreePhase::Ready
                        && worktree.path == selected.worktree.path
                        && worktree.repository == selected.worktree.repository,
                    "the landed worktree changed during the fast-forward"
                );
                worktree.landed = Some(LandedTip {
                    target: target.reference.clone(),
                    tip: git.tip.clone(),
                });
                configuration.save_worktrees(&store).await?;
                #[cfg(test)]
                crate::test_support::pause_at(&self.app.sessions.landing_record_pause).await;
                let landed = crate::flows::events::EventKind::WorktreeLanded {
                    worktree: selected.worktree.id.clone(),
                    target: target.reference.clone(),
                    tip: git.tip.clone(),
                };
                self.app
                    .services
                    .flow_events
                    .workspace
                    .record_async(crate::application::flow_events::event(
                        selected.project.id.clone(),
                        lander.actor.clone(),
                        landed,
                    ))
                    .await;
                Ok(())
            })
            .await
    }

    /// Observes the worktree and reports the check step; `None` when landing stops here.
    async fn check(
        &self,
        report: &mut LandReport,
        log: &mut GitLog,
        selected: &Selected,
        request: &LandRequest,
    ) -> Option<Readiness> {
        let options = request.options;
        let readiness = self.observe(selected, &request.lander, log).await;
        let calls = log.take();
        let readiness = match readiness {
            Ok(readiness) => readiness,
            Err(error) => {
                report.traced("check", StepState::Failed, format!("{error:#}"), calls);
                return None;
            }
        };
        let git = &readiness.git;
        readiness.target_name().clone_into(&mut report.target);
        report.from = git
            .target
            .as_ref()
            .map(|t| t.old.clone())
            .unwrap_or_default();
        report.to.clone_from(&git.tip);
        report.commits.clone_from(&git.commits);
        report.checks.clone_from(&readiness.checks);
        report.blockers = readiness.blockers(options, &request.lander);
        if let Some(expected) = &request.expected_head
            && expected != &git.tip
        {
            block(
                &mut report.blockers,
                "head_changed",
                format!(
                    "Expected worktree head {expected}, found {}. Review the new head before landing.",
                    git.tip
                ),
                false,
            );
        }
        let refused = report.blockers.iter().any(|b| !overridden(b, options));
        let (state, detail) = match (refused, readiness.already_landed()) {
            (true, _) => (
                StepState::Refused,
                format!(
                    "{} blocker{}",
                    report.blockers.len(),
                    plural(report.blockers.len())
                ),
            ),
            (false, true) => (StepState::Ok, format!("already on {}", report.target)),
            (false, false) => (
                StepState::Ok,
                format!(
                    "{} commit{} to land on {}",
                    git.ahead,
                    plural(git.ahead),
                    report.target
                ),
            ),
        };
        report.traced("check", state, detail, calls);
        (!refused).then_some(readiness)
    }

    /// The fast-forward step: `Some(true)` when it moved the target, `Some(false)` when an
    /// earlier land already had, `None` when it failed. An `Err` is `admit`'s refusal: asked
    /// after the last Git reads, so nothing but the merge itself follows its answer.
    async fn merge<A, F>(
        &self,
        report: &mut LandReport,
        log: &mut GitLog,
        readiness: &Readiness,
        selected: &Selected,
        admit: &A,
    ) -> Result<Option<bool>>
    where
        A: Fn() -> F + Send + Sync,
        F: std::future::Future<Output = Result<()>> + Send,
    {
        let git = &readiness.git;
        let Some(target) = &git.target else {
            report.step("fast_forward", StepState::Failed, "no target branch");
            return Ok(None);
        };
        if !readiness.already_landed()
            && let Err(error) = land::recheck(
                log,
                &selected.checkout,
                Path::new(&selected.worktree.path),
                target,
                &git.tip,
            )
            .await
        {
            let detail = format!("{error:#}");
            report.traced("fast_forward", StepState::Failed, detail, log.take());
            return Ok(None);
        }
        #[cfg(test)]
        crate::test_support::pause_at(&self.app.sessions.landing_merge_pause).await;
        self.app
            .sessions
            .session_read_operation(async { admit().await })
            .await?;
        if readiness.already_landed() {
            report.step(
                "fast_forward",
                StepState::Skipped,
                format!("{} is already on {}", short(&git.tip), target.name),
            );
            return Ok(Some(false));
        }
        let result = land::fast_forward(log, &selected.checkout, &git.tip).await;
        let calls = log.take();
        match result {
            Ok(()) => {
                let detail = format!(
                    "{}: {}..{} ({} commit{})",
                    target.name,
                    short(&target.old),
                    short(&git.tip),
                    git.ahead,
                    plural(git.ahead)
                );
                report.traced("fast_forward", StepState::Ok, detail, calls);
                Ok(Some(true))
            }
            Err(error) => {
                report.traced(
                    "fast_forward",
                    StepState::Failed,
                    format!("{error:#}"),
                    calls,
                );
                Ok(None)
            }
        }
    }

    /// Sweeps ignored files, then removes the worktree and its branch.
    async fn clean_up<A, F>(
        &self,
        report: &mut LandReport,
        readiness: &Readiness,
        selected: Selected,
        lander: crate::flows::events::Actor,
        admit: A,
    ) where
        A: Fn() -> F + Send + Sync + 'static,
        F: std::future::Future<Output = Result<()>> + Send,
    {
        // Stopped sessions stay attached, and one may have attached since the check.
        let users = self
            .app
            .sessions
            .worktree_attachments(&selected.worktree)
            .await;
        if !users.is_empty() {
            let why = format!(
                "{} still attached; move or remove them, then `slopctl worktree remove --delete-branch`",
                users.join(", ")
            );
            report.step("sweep", StepState::Skipped, why.clone());
            report.step("remove", StepState::Skipped, why);
            return;
        }
        let (swept, removed) = crate::application::worktrees::Worktrees::new(&self.app)
            .sweep_and_remove(selected.project.name, selected.worktree.id, lander, admit)
            .await;
        match (swept, &removed) {
            (Some(swept), Err(error)) if !swept.done => {
                report.traced(
                    "sweep",
                    StepState::Failed,
                    format!("{error:#}"),
                    swept.calls,
                );
                report.step(
                    "remove",
                    StepState::Skipped,
                    "run land again, or `slopctl worktree remove --delete-branch`",
                );
                return;
            }
            (Some(swept), _) => {
                report.traced("sweep", StepState::Ok, "removed ignored files", swept.calls);
            }
            (None, _) => report.step("sweep", StepState::Skipped, "the removal did not start"),
        }
        match removed {
            Ok(()) => report.step(
                "remove",
                StepState::Ok,
                format!(
                    "removed the worktree and branch {}",
                    readiness
                        .git
                        .branch
                        .as_deref()
                        .map_or("", |b| b.strip_prefix("refs/heads/").unwrap_or(b))
                ),
            ),
            Err(error) => report.step(
                "remove",
                StepState::Failed,
                format!("{error:#}. Run land again, or `slopctl worktree remove --delete-branch`."),
            ),
        }
    }

    /// Stops each session through the lifecycle path, rechecking first that the lander
    /// may still stop it and that it took no task since the check.
    async fn stop_sessions(&self, report: &mut LandReport, lander: &Lander, names: Vec<String>) {
        let mut lines = Vec::new();
        let mut failed = false;
        for name in names {
            let busy = match self.app.sessions.task_store().all_tasks_async().await {
                Ok(tasks) => tasks
                    .iter()
                    .any(|task| !task.status.is_terminal() && task.to == name),
                Err(error) => {
                    failed = true;
                    lines.push(format!("{name}: {error:#}"));
                    continue;
                }
            };
            let result = if busy {
                Err(anyhow!("took a task since the check; not stopped"))
            } else if !self
                .app
                .sessions
                .worker_lifecycle_ok(&lander.cap, &name)
                .await
            {
                Err(anyhow!("no longer yours to stop"))
            } else {
                self.app.sessions.stop(&name).await
            };
            match result {
                Ok(()) => lines.push(format!("{name}: stopped")),
                Err(error) => {
                    failed = true;
                    lines.push(format!("{name}: {error:#}"));
                }
            }
        }
        let state = if failed {
            StepState::Failed
        } else {
            StepState::Ok
        };
        report.step("stop_sessions", state, lines.join("; "));
    }

    /// The record and its project. The main checkout has nothing to land onto.
    async fn select(&self, project: &str, selector: &str) -> Result<Selected> {
        let config = self.app.config_authority.read_config().await;
        let project = config
            .project(project)
            .ok_or_else(|| anyhow!("no project {project}"))?
            .clone();
        drop(config);
        let store = self.app.workspace.configuration.records.worktrees();
        let id = crate::worktrees::resolution::selected_id(&store, &project, selector)?;
        if id == "main" || id.is_empty() {
            bail!("the main checkout is what land moves; name a worktree");
        }
        let worktree = store
            .worktrees
            .into_iter()
            .find(|w| w.id == id && w.project_id == project.id && !project.id.is_empty())
            .ok_or_else(|| anyhow!("no worktree {selector} in project {}", project.name))?;
        let checkout = PathBuf::from(expand(&project.dir));
        Ok(Selected {
            project,
            worktree,
            checkout,
        })
    }

    async fn observe(
        &self,
        selected: &Selected,
        lander: &Lander,
        log: &mut GitLog,
    ) -> Result<Readiness> {
        let worktree = &selected.worktree;
        let git = land::observe(
            log,
            &selected.checkout,
            Path::new(&worktree.path),
            Path::new(&worktree.repository),
        )
        .await?;
        let projects =
            crate::application::boards::identities(&*self.app.config_authority.read_config().await);
        let cards = self
            .app
            .services
            .boards
            .landing_cards(
                projects,
                worktree.id.clone(),
                vec![
                    worktree.id.clone(),
                    worktree.name.clone(),
                    worktree.path.clone(),
                ],
            )
            .await?;
        let attached = self.app.sessions.worktree_attachments(worktree).await;
        let unfinished: Vec<_> = self
            .app
            .sessions
            .task_store()
            .all_tasks_async()
            .await?
            .into_iter()
            .filter(|task| !task.status.is_terminal())
            .filter(|task| {
                cards.iter().any(|card| card.tasks.contains(&task.id))
                    || attached.contains(&task.to)
            })
            .collect();
        let busy: Vec<String> = attached
            .iter()
            .filter(|name| unfinished.iter().any(|task| task.to == **name))
            .cloned()
            .collect();
        let mut stoppable = Vec::new();
        for name in attached.iter().filter(|name| **name != lander.name) {
            if self
                .app
                .sessions
                .worker_lifecycle_ok(&lander.cap, name)
                .await
            {
                stoppable.push(name.clone());
            }
        }
        let tasks = unfinished
            .into_iter()
            .map(|task| {
                let status = serde_json::to_value(task.status)
                    .ok()
                    .and_then(|status| status.as_str().map(str::to_owned))
                    .unwrap_or_default();
                let line = format!("Task {} to {} is still {status}.", task.id, task.to);
                (task.id, line)
            })
            .collect();
        let mut moved = Vec::new();
        for card in &cards {
            if card.reviewed_head.is_empty() || card.reviewed_head == git.tip {
                continue;
            }
            let since =
                land::commits_since(log, &selected.checkout, &card.reviewed_head, &git.tip).await?;
            moved.push((card.key.clone(), since));
        }
        let checks = self.check_verdicts(selected, &git, log).await?;
        Ok(Readiness {
            worktree: worktree.clone(),
            git,
            cards,
            attached,
            stoppable,
            busy,
            tasks,
            moved,
            checks,
            require_signed: selected.project.land.require_signed,
        })
    }

    /// The project's checks against the tip's tree, from the recorded runs; land never
    /// runs one. Empty when the project requires none or there is no target to judge by.
    async fn check_verdicts(
        &self,
        selected: &Selected,
        git: &Observation,
        log: &mut GitLog,
    ) -> Result<Vec<crate::checks::Verdict>> {
        let project = &selected.project;
        if !project.land.require_checks || project.checks.is_empty() || git.target.is_none() {
            return Ok(Vec::new());
        }
        let worktree = Path::new(&selected.worktree.path);
        let changed = crate::checks::tree::changed_paths(&selected.checkout, worktree).await?;
        let tree = log
            .read(
                worktree,
                &["rev-parse", "--verify", &format!("{}^{{tree}}", git.tip)],
            )
            .await?;
        let runs = crate::application::checks::Checks::new(&self.app)
            .worktree_runs(&project.id, &selected.worktree.id)
            .await;
        Ok(crate::checks::verdicts(
            &project.checks,
            &changed,
            &tree,
            &runs,
        ))
    }

    /// A dry run's planned steps, in the order a land would run them.
    fn plan(
        report: &mut LandReport,
        readiness: &Readiness,
        selected: &Selected,
        request: &LandRequest,
    ) {
        let options = request.options;
        let git = &readiness.git;
        if readiness.already_landed() {
            report.step(
                "fast_forward",
                StepState::Skipped,
                format!("already on {}", report.target),
            );
        } else {
            report.step(
                "fast_forward",
                StepState::Planned,
                format!(
                    "{}: {}..{} ({} commit{})",
                    report.target,
                    short(&report.from),
                    short(&git.tip),
                    git.ahead,
                    plural(git.ahead)
                ),
            );
        }
        let cards: Vec<&str> = readiness.cards.iter().map(|c| c.key.as_str()).collect();
        if cards.is_empty() {
            report.step("board", StepState::Skipped, "no linked cards");
        } else {
            report.step(
                "board",
                StepState::Planned,
                format!("comment on and move to done: {}", cards.join(", ")),
            );
        }
        let stops = readiness.stops(options, &request.lander);
        if readiness.cleanup(options) && !readiness.attached.is_empty() {
            if !stops.is_empty() {
                report.step("stop_sessions", StepState::Planned, stops.join(", "));
            }
            let why = "stopped sessions stay attached, so the worktree is kept";
            report.step("sweep", StepState::Skipped, why);
            report.step("remove", StepState::Skipped, why);
        } else if readiness.cleanup(options) {
            report.step(
                "sweep",
                StepState::Planned,
                format!("git clean -fdX in {}", selected.worktree.path),
            );
            report.step(
                "remove",
                StepState::Planned,
                "remove the worktree and delete its branch",
            );
        } else {
            report.step("sweep", StepState::Skipped, "the worktree is kept");
            report.step("remove", StepState::Skipped, "the worktree is kept");
        }
    }

    /// Best effort: a failure is reported and never rolls Git back. A rerun after the
    /// fast-forward comments only on cards not yet in their done column.
    async fn record_on_board(
        &self,
        report: &mut LandReport,
        readiness: &Readiness,
        request: &LandRequest,
        merged: bool,
    ) {
        if readiness.cards.is_empty() {
            report.step("board", StepState::Skipped, "no linked cards");
            return;
        }
        let git = &readiness.git;
        let mut comment = format!(
            "Landed {}..{} on {} ({} commit{}).",
            short(&report.from),
            short(&git.tip),
            report.target,
            git.ahead,
            plural(git.ahead)
        );
        if !merged {
            comment = format!("Landed {} on {}.", short(&git.tip), report.target);
        }
        let options = request.options;
        let projects =
            crate::application::boards::identities(&*self.app.config_authority.read_config().await);
        let lander = &request.lander.actor;
        let mut lines = Vec::new();
        let mut failed = false;
        for card in &readiness.cards {
            let mut text = comment.clone();
            if options.force_checklist && !card.open_items.is_empty() {
                text.push_str(" Checklist forced.");
            }
            if options.force_review && readiness.moved.iter().any(|(key, _)| *key == card.key) {
                text.push_str(" Landed although the branch moved since review.");
            }
            text.push_str(&checks_line(readiness, request));
            let comment = (merged || !card.done).then_some(text);
            let result = self
                .app
                .services
                .boards
                .record_landing(projects.clone(), card, lander, comment)
                .await;
            lines.push(match result {
                Err(error) => {
                    failed = true;
                    format!("{}: {error:#}", card.key)
                }
                Ok(()) if card.done_column.is_empty() => {
                    format!("{}: commented; the board has no done column", card.key)
                }
                Ok(()) => format!("{}: done", card.key),
            });
        }
        let state = if failed {
            StepState::Failed
        } else {
            StepState::Ok
        };
        report.step("board", state, lines.join("; "));
    }
}

#[cfg(test)]
#[path = "landing_tests.rs"]
mod tests;
