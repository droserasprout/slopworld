//! What the Land dialog shows for a daemon LandReply: the commits, each blocker with its
//! fix and override, the steps with the Git commands of failed ones, and whether Land
//! may run. The daemon decides readiness; this only reads its reply. `LandDialog.tsx`
//! renders it; `ProjectsService.land` sends the request.

import type { LandOptions } from "../../app/services/projects";
import type { CheckRun, LandBlocker, LandReply, LandStep } from "../../protocol/gen/slopworld_pb";

/**
 * The flags that let an overridable blocker through. The daemon offers all but
 * `stopSessions` to root only; skipping the checks also needs a reason.
 */
export interface LandOverrides {
  readonly forceChecklist: boolean;
  readonly forceReview: boolean;
  readonly stopSessions: boolean;
  readonly skipChecks: boolean;
}

export const NO_OVERRIDES: LandOverrides = {
  forceChecklist: false,
  forceReview: false,
  stopSessions: false,
  skipChecks: false,
};

const OVERRIDES: Readonly<Record<string, { key: keyof LandOverrides; label: string }>> = {
  checklist_open: { key: "forceChecklist", label: "Land with the checklist open" },
  review_moved: { key: "forceReview", label: "Land although the branch moved since review" },
  attached: { key: "stopSessions", label: "Stop these agents (the worktree is then kept)" },
  checks: { key: "skipChecks", label: "Land without passed checks" },
};

const FIXES: Readonly<Record<string, string>> = {
  not_ready: "Wait for the worktree to be ready, or remove it.",
  dirty: "Commit or discard the worktree's changes.",
  detached: "Check out a branch in the worktree.",
  target_detached: "Check out a branch in the main checkout.",
  nothing_to_land: "Commit something in the worktree first.",
  not_fast_forward: "Rebase the worktree's branch onto the target.",
  target_elsewhere: "Switch the other checkout to another branch.",
  target_dirty: "Commit or remove the main checkout's changes; land never stashes.",
  checklist_open: "Tick or remove the card's open checklist items.",
  review_moved: "Review again: move the card out of review and back.",
  task_running: "Wait for the task to end, or cancel it.",
  attached: "Stop, move or remove the agents and terminals.",
  checks: "Run the checks below and land once they pass.",
  unsigned: "Sign the commits, or turn off the project's signature requirement.",
};

export interface BlockerView {
  readonly code: string;
  readonly message: string;
  readonly fix: string;
  /** The toggle that lets it through, when the daemon offers one to this caller. */
  readonly override?: { readonly key: keyof LandOverrides; readonly label: string };
}

export function blockerViews(reply: LandReply): BlockerView[] {
  return reply.blockers.map((blocker) => ({
    code: blocker.code,
    message: blocker.message,
    fix: FIXES[blocker.code] ?? "",
    override: blocker.overridable ? OVERRIDES[blocker.code] : undefined,
  }));
}

function overridden(blocker: LandBlocker, overrides: LandOverrides): boolean {
  const override = OVERRIDES[blocker.code];
  return blocker.overridable && !!override && overrides[override.key];
}

function canSkipChecks(reply: LandReply): boolean {
  return reply.blockers.some((blocker) => blocker.code === "checks" && blocker.overridable);
}

/** Forget the skip when the checks no longer offer it, e.g. after a passed run. */
export function reconcileOverrides(reply: LandReply, overrides: LandOverrides): LandOverrides {
  const observed = reply.steps.some(
    (step) => step.name === "check" && (step.state === "ok" || step.state === "refused"),
  );
  return overrides.skipChecks && observed && !canSkipChecks(reply) ? { ...overrides, skipChecks: false } : overrides;
}

/**
 * The dry run must have no failed steps and every blocker must be overridden. A check
 * step refused before the skip reason was entered may now pass: the real land rechecks
 * all blockers with the current reason.
 */
export function canLand(reply: LandReply | undefined, overrides: LandOverrides, skipReason = ""): boolean {
  if (!reply) return false;
  if (overrides.skipChecks && !skipReason.trim()) return false;
  const skippingChecks = overrides.skipChecks && canSkipChecks(reply);
  if (
    reply.steps.some(
      (step) => step.state === "failed" || (step.state === "refused" && !(step.name === "check" && skippingChecks)),
    )
  )
    return false;
  return reply.blockers.every((blocker) => overridden(blocker, overrides));
}

/** The request flags for the toggles; the reason goes only with the skip it explains. */
export function landOptions(
  dryRun: boolean,
  keepWorktree: boolean,
  overrides: LandOverrides,
  skipReason: string,
): LandOptions {
  const { skipChecks, ...flags } = overrides;
  const reason = skipReason.trim();
  return { dryRun, keepWorktree, ...flags, ...(skipChecks && reason && { skipChecksReason: reason }) };
}

export interface CheckView {
  readonly name: string;
  readonly state: string;
  /** The run whose log explains the state; empty without one. */
  readonly run: string;
}

const CHECK_STATES: Readonly<Record<string, string>> = {
  passed: "passed on this tree",
  not_needed: "not needed",
};

/** Each check land judged, with the run whose log explains it. */
export function checkViews(reply: LandReply): CheckView[] {
  return reply.checks.map((check) => ({
    name: check.name,
    state:
      CHECK_STATES[check.state] ??
      (check.runStatus ? `no passed run on this tree (latest ${check.runStatus})` : "never run"),
    run: check.run,
  }));
}

const RUN_ENDED = new Set(["passed", "failed", "timed_out", "canceled", "interrupted"]);

/** Whether every run in `ids` has ended; unknown runs count as ended. */
export function runsEnded(runs: readonly CheckRun[], ids: readonly string[]): boolean {
  return ids.every((id) => {
    const run = runs.find((candidate) => candidate.id === id);
    return !run || RUN_ENDED.has(run.status);
  });
}

export interface StepView {
  readonly name: string;
  readonly state: string;
  readonly detail: string;
  /** The Git commands of a failed step, one block each, for debugging from anywhere. */
  readonly calls: string[];
}

const STEP_NAMES: Readonly<Record<string, string>> = {
  check: "Check",
  fast_forward: "Fast-forward",
  board: "Board",
  stop_sessions: "Stop agents",
  sweep: "Sweep ignored files",
  remove: "Remove worktree",
};

export function stepViews(steps: readonly LandStep[]): StepView[] {
  return steps.map((step) => ({
    name: STEP_NAMES[step.name] ?? step.name,
    state: step.state,
    detail: step.detail,
    calls:
      step.state === "failed"
        ? step.calls.map((call) => {
            const line = `$ ${call.argv.join(" ")}  (in ${call.cwd}, exit ${call.exit})`;
            return call.stderrTail ? `${line}\n${call.stderrTail}` : line;
          })
        : [],
  }));
}

export function short(sha: string): string {
  return sha.slice(0, 7);
}

/** The commit range heading: `main ← bbbbbbb (aaaaaaa..bbbbbbb)`. */
export function rangeLabel(reply: LandReply): string {
  return `${reply.target} ← ${short(reply.to)}  (${short(reply.from)}..${short(reply.to)})`;
}

/** A refused check has made no changes: keep the plan and its blocker controls visible. */
export function isLandOutcome(reply: LandReply, dryRun: boolean): boolean {
  return !dryRun && (reply.landed || !reply.steps.some((step) => step.name === "check" && step.state === "refused"));
}

/** One line on the outcome of a land (not a dry run). */
export function outcome(reply: LandReply): string {
  const failed = reply.steps.find((step) => step.state === "failed");
  if (!reply.landed) return failed ? `Not landed: ${STEP_NAMES[failed.name] ?? failed.name} failed.` : "Not landed.";
  if (failed)
    return `Landed on ${reply.target}, but ${STEP_NAMES[failed.name] ?? failed.name} failed. Land again to finish.`;
  return `Landed on ${reply.target}.`;
}
