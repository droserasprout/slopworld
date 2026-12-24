//! What acts on a flow from its row's menu, and what the menu shares with the flow's page:
//! opening it, and why Start and Try are off. The builder is pure; `FlowsService` and
//! `RunsService` do the work. Approve is not here: approval is given beside the source.

import type { AppContext } from "../../app/context";
import { FLOW_MODES, type FlowMode, flowMode, MODE_LABELS, modeBlocked } from "../../app/services/flows";
import { clearable } from "../../app/services/runs";
import type { FlowSummary, Project } from "../../protocol/gen/slopworld_pb";
import { fail } from "../../ui/kit/failure";
import { showNotice } from "../../ui/kit/notice";
import { type MenuItem, menuGroups } from "../../ui/kit/overlay";
import { confirmSubmission } from "../../ui/kit/prompts";
import { confirmClear } from "./runActions";
import { startFlowDialog, tryFlowDialog } from "./StartDialog";

/** Tells one request for a tab from the next, so an open page follows the same one again. */
let navigations = 0;

/** One flow's page, at `tab` when given; opening it again brings the open page forward. */
export function openFlow(app: AppContext, project: string, name: string, tab?: "source"): void {
  app.workspace.open("flow", tab ? { project, name, tab, nav: String(++navigations) } : { project, name }, {
    reuseBy: ["project", "name"],
  });
}

/** A project's display name from the catalog, else its ID. */
export function projectLabel(catalog: readonly { project: Project }[] | null, id: string): string {
  return catalog?.find((each) => each.project.id === id)?.project.name || id;
}

/** Why Start is off for a saved flow, or null when it can start. */
export function startBlocked(summary: FlowSummary | undefined): string | null {
  if (!summary) return "Loading…";
  if (!summary.triggers.some((trigger) => trigger.type === "start"))
    return "This flow starts only on its triggers: declare on=start() to start it by hand.";
  if (!summary.valid) return "Fix the errors and failing tests first: an invalid flow cannot run.";
  if (summary.mode === "off") return "Switch the flow On or to Dry run first.";
  return null;
}

/** Why Try is off for a saved flow, or null when it can dry-run. */
export function tryBlocked(summary: FlowSummary | undefined): string | null {
  return summary?.valid ? null : "Fix the errors and failing tests first: an invalid flow cannot dry-run.";
}

/** A flow row's menu. */
export function flowMenu(app: AppContext, flow: FlowSummary): MenuItem[] {
  const { project, name } = flow;
  const noStart = startBlocked(flow);
  const noTry = tryBlocked(flow);
  return menuGroups(
    [
      { label: "Open", run: () => openFlow(app, project, name) },
      { label: "Open source", run: () => openFlow(app, project, name, "source") },
    ],
    [
      { label: "Start…", disabled: !!noStart, tip: noStart ?? undefined, run: () => startFlowDialog(flow) },
      { label: "Try…", disabled: !!noTry, tip: noTry ?? undefined, run: () => tryFlowDialog(flow) },
    ],
    [{ label: "Mode", children: () => modeItems(app, flow) }],
    [{ label: "Clear done and cancelled runs", run: () => void clearFlowRuns(app, flow) }],
    [
      {
        label: "Delete flow",
        danger: true,
        disabled: flow.liveRuns > 0,
        tip: flow.liveRuns > 0 ? "Cancel its live runs first." : undefined,
        run: () => confirmDelete(app, flow),
      },
    ],
  );
}

function modeItems(app: AppContext, flow: FlowSummary): MenuItem[] {
  const current = flowMode(flow.mode);
  return FLOW_MODES.map((mode) => {
    const blocked = mode === current ? null : modeBlocked(flow, mode);
    return {
      label: MODE_LABELS[mode],
      checked: mode === current,
      disabled: !!blocked,
      tip: blocked ?? undefined,
      run: () => {
        if (mode !== current) setMode(app, flow, mode);
      },
    };
  });
}

function setMode(app: AppContext, flow: FlowSummary, mode: FlowMode): void {
  void app.services.flows.settings(flow.project, flow.name, { mode }).catch((error) => fail("Change mode", error));
}

/** Reads the flow's runs afresh, so the question counts what is there now, and asks. */
async function clearFlowRuns(app: AppContext, flow: FlowSummary): Promise<void> {
  try {
    const runs = clearable(await app.services.runs.read({ project: flow.project, flow: flow.name }));
    if (runs.length) confirmClear(app, runs, flow.name);
    else showNotice(`No done or cancelled runs of ${flow.name}.`);
  } catch (error) {
    fail("Clear runs", error);
  }
}

function confirmDelete(app: AppContext, { project, name }: FlowSummary): void {
  const label = projectLabel(app.services.projects.catalog.value.get(), project);
  confirmSubmission(
    "Delete flow",
    `Delete flow ${name} of ${label} and its tests? This cannot be undone. Flows that load ${name}.star stop working. Its past runs stay until you remove them.`,
    async () => {
      await app.services.flows.remove(project, name);
      // A page holding an unsaved draft stays: it is the only copy left.
      app.workspace.closeShowing("flow", (props) => props.project === project && props.name === name);
    },
  );
}
