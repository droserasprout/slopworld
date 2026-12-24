//! What acts on runs from their menus: a row's menu, the run page's ⋯ menu, and clearing ended
//! runs, with their confirmations. The builders are pure; `RunsService` does the work. Retry
//! and Skip are on the run page only, which shows the call in question.

import type { AppContext } from "../../app/context";
import { isLive, needsYou } from "../../app/services/runs";
import type { RunSummary, RunsRemoved, SessionView } from "../../protocol/gen/slopworld_pb";
import { fail } from "../../ui/kit/failure";
import { showNotice } from "../../ui/kit/notice";
import { type MenuItem, menuGroups } from "../../ui/kit/overlay";
import { confirmDialog, confirmSubmission } from "../../ui/kit/prompts";
import { openRun } from "../inbox/links";

/** Reasons a notice spells out; the rest are counted. */
const REASONS_SHOWN = 3;

/** How a menu cancels its run or sends the run's fixes to `agent`. */
export type RunAct = (action: "cancel" | "reassign", agent?: string) => void;

/** Agents a run's fixes can go to: configured, non-worker agent sessions on this daemon. */
export function reassignAgents(sessions: readonly SessionView[]): SessionView[] {
  return sessions.filter(
    (session) => !session.host && !session.ephemeral && !session.worker?.enabled && session.launch?.agent,
  );
}

/** A run row's menu. `flow` opens the run's flow, where the list spans flows; not when it is gone. */
export function runMenu(
  app: AppContext,
  run: RunSummary,
  flow?: { readonly listed: boolean; open(): void },
): MenuItem[] {
  const open: MenuItem[] = [{ label: needsYou(run) ? "Decide" : "Open", run: () => openRun(app, run.id) }];
  if (flow)
    open.push({
      label: "Open flow",
      disabled: !flow.listed,
      tip: flow.listed ? undefined : "This flow was deleted.",
      run: () => flow.open(),
    });
  return menuGroups(open, runActionItems(app, run, rowAct(app, run)));
}

/** What the daemon offers on a run: a live one's fixes and its cancel, an ended one's removal. */
export function runActionItems(app: AppContext, run: RunSummary, act: RunAct): MenuItem[] {
  if (!isLive(run)) return [{ label: "Remove run", danger: true, run: () => confirmRemove(app, run) }];
  // Read when the menu opens, so agents that started after the view opened are offered.
  const agents = reassignAgents(app.hub.sessions.get());
  return menuGroups(
    [
      {
        label: "Send fixes to",
        disabled: !agents.length,
        children: () => agents.map(({ name }) => ({ label: name, run: () => act("reassign", name) })),
      },
    ],
    [
      {
        label: "Cancel run",
        danger: true,
        tip: "Withdraws its decisions and cancels open tasks it sent; agents and worktrees it created stay.",
        run: () => confirmDialog("Cancel this run?", () => act("cancel"), true),
      },
    ],
  );
}

/** Acts from a row, which has no place of its own for a failure. */
function rowAct(app: AppContext, run: RunSummary): RunAct {
  return (action, agent) => {
    void app.services.runs
      .act(run.id, action, agent)
      .then(() => {
        if (agent) noticeReassigned(run.id, agent);
      })
      .catch((error) => fail(action === "cancel" ? "Cancel run" : "Send fixes", error));
  };
}

export function noticeReassigned(id: string, agent: string): void {
  showNotice(`Fixes of run ${id} now go to ${agent}`, "success");
}

function confirmRemove(app: AppContext, run: RunSummary): void {
  confirmSubmission(
    "Remove run",
    `Remove run ${run.id} of ${run.flow}? Its timeline, log and inputs are deleted. Tasks, worktrees and agents it created stay.`,
    () => removeRuns(app, [run.id]),
  );
}

/** Asks to remove exactly `runs`: one that ends while the dialog is open was not counted, so it stays. */
export function confirmClear(app: AppContext, runs: readonly Pick<RunSummary, "id">[], flow?: string): void {
  const ids = runs.map(({ id }) => id);
  confirmSubmission("Clear runs", clearPrompt(ids.length, flow), () => removeRuns(app, ids));
}

export function clearPrompt(count: number, flow?: string): string {
  const of = flow ? ` of ${flow}` : "";
  return count === 1
    ? `Remove 1 run${of}? Its timeline, log and inputs are deleted. Failed runs, and what the run created, stay.`
    : `Remove ${count} done and cancelled runs${of}? Their timelines, logs and inputs are deleted. Failed runs, and what the runs created, stay.`;
}

/** Removes the runs, closes their pages and names those the daemon kept. */
async function removeRuns(app: AppContext, ids: readonly string[]): Promise<void> {
  const { kept } = await app.services.runs.remove(ids);
  // What was not kept is gone, by this request or by an earlier one whose reply was lost.
  const staying = new Set(kept.map(({ id }) => id));
  const gone = new Set(ids.filter((id) => !staying.has(id)));
  app.workspace.closeShowing("run", ({ id }) => id !== undefined && gone.has(id));
  const notice = keptNotice(gone.size, kept);
  if (notice) showNotice(notice);
}

/** What to say when the daemon kept some runs, or null when none. */
export function keptNotice(removed: number, kept: RunsRemoved["kept"]): string | null {
  if (!kept.length) return null;
  const reasons = kept.slice(0, REASONS_SHOWN).map(({ id, reason }) => `run ${id} ${reason}`);
  const more = kept.length - reasons.length;
  if (more) reasons.push(`and ${more} more`);
  const count = removed ? `Removed ${removed} ${removed === 1 ? "run" : "runs"}. ` : "";
  return `${count}Kept ${kept.length}: ${reasons.join("; ")}.`;
}
