import { create, type MessageInitShape } from "@bufbuild/protobuf";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AppContext } from "../src/app/context";
import { Value } from "../src/hub/value";
import {
  type FlowSummary,
  FlowSummarySchema,
  type RunSummary,
  RunSummarySchema,
  RunsRemovedSchema,
  SessionViewSchema,
} from "../src/protocol/gen/slopworld_pb";
import type { MenuItem } from "../src/ui/kit/overlay";
import { flowMenu } from "../src/views/flows/flowActions";
import { clearPrompt, confirmClear, keptNotice, runActionItems, runMenu } from "../src/views/flows/runActions";
import { groups } from "../src/workspace/layout";
import { Workspace } from "../src/workspace/workspace";
import { tick } from "./support";

/** The confirmation last asked: its title, its message and what accepting it does. */
interface Asked {
  title: string;
  message: string;
  run: () => unknown;
}
const { asked, notices } = vi.hoisted(() => ({ asked: [] as Asked[], notices: [] as string[] }));
vi.mock("../src/ui/kit/prompts", () => ({
  confirmSubmission: (title: string, message: string, run: () => unknown) => asked.push({ title, message, run }),
  confirmDialog: (message: string, run: () => unknown) => asked.push({ title: "Confirm", message, run }),
}));
vi.mock("../src/ui/kit/notice", () => ({ showNotice: (text: string) => notices.push(text) }));

beforeEach(() => {
  asked.length = 0;
  notices.length = 0;
});

const run = (id: string, status: string): RunSummary =>
  create(RunSummarySchema, { id, project: "p1", flow: "deliver", status });

const flow = (fields: MessageInitShape<typeof FlowSummarySchema> = {}): FlowSummary =>
  create(FlowSummarySchema, {
    project: "p1",
    name: "deliver",
    mode: "on",
    valid: true,
    approval: "approved",
    triggers: [{ type: "start" }],
    ...fields,
  } as MessageInitShape<typeof FlowSummarySchema>);

function fake() {
  const workspace = new Workspace(() => true);
  const runs = {
    act: vi.fn(async (_id: string, _action: string, _agent?: string) => undefined),
    read: vi.fn(async (_filter: object): Promise<RunSummary[]> => []),
    remove: vi.fn(async (ids: readonly string[]) => create(RunsRemovedSchema, { removed: [...ids] })),
  };
  const flows = {
    settings: vi.fn(async (_project: string, _name: string, _body: object) => undefined),
    remove: vi.fn(async (_project: string, _name: string) => undefined),
  };
  const sessions = new Value([create(SessionViewSchema, { name: "lead", launch: { agent: "claude" } })]);
  const catalog = { value: new Value([{ project: { id: "p1", name: "Shop" } }]) };
  const app = { hub: { sessions }, workspace, services: { runs, flows, projects: { catalog } } };
  const views = () =>
    groups(workspace.layout.get()!).flatMap(({ panes }) => panes.map(({ view, props }) => props.id ?? view));
  return { app: app as unknown as AppContext, workspace, runs, flows, sessions, views };
}

/** Labels by group. */
function labels(items: readonly MenuItem[]): string[][] {
  const out: string[][] = [[]];
  for (const item of items) item.separator ? out.push([]) : out.at(-1)!.push(item.label);
  return out;
}
const find = (items: readonly MenuItem[], label: string) => items.find((item) => item.label === label)!;
const choose = (items: readonly MenuItem[], label: string) => find(items, label).run!();

describe("run menus", () => {
  it("offers a live run's actions, and Decide where it needs you", () => {
    const { app } = fake();
    for (const [status, open] of [
      ["running", "Open"],
      ["waiting", "Open"],
      ["needs_you", "Decide"],
      ["uncertain", "Decide"],
    ] as const) {
      const items = runMenu(app, run("r1", status));
      expect(labels(items)).toEqual([[open], ["Send fixes to"], ["Cancel run"]]);
      expect(items.filter(({ danger }) => danger).map(({ label }) => label)).toEqual(["Cancel run"]);
    }
  });

  it("offers only removal of an ended run, on its page too", () => {
    const { app } = fake();
    for (const status of ["done", "failed", "cancelled"]) {
      expect(labels(runMenu(app, run("r1", status)))).toEqual([["Open"], ["Remove run"]]);
      const page = runActionItems(app, run("r1", status), vi.fn());
      expect(page).toMatchObject([{ label: "Remove run", danger: true }]);
    }
  });

  it("opens the run's flow where the list spans flows, unless it was deleted", () => {
    const { app } = fake();
    const open = vi.fn();
    const items = runMenu(app, run("r1", "done"), { listed: true, open });
    expect(labels(items)[0]).toEqual(["Open", "Open flow"]);
    expect(find(items, "Open flow").disabled).toBe(false);
    choose(items, "Open flow");
    expect(open).toHaveBeenCalledOnce();
    expect(find(runMenu(app, run("r1", "done"), { listed: false, open }), "Open flow")).toMatchObject({
      disabled: true,
      tip: "This flow was deleted.",
    });
  });

  it("cancels after asking, sends fixes to an agent, and says what failed", async () => {
    const { app, runs, sessions } = fake();
    const items = runMenu(app, run("r1", "waiting"));
    choose(items, "Cancel run");
    expect(asked[0]!.message).toBe("Cancel this run?");
    expect(runs.act).not.toHaveBeenCalled();
    asked[0]!.run();
    expect(runs.act).toHaveBeenLastCalledWith("r1", "cancel", undefined);

    choose(find(items, "Send fixes to").children!(), "lead");
    await tick();
    expect(runs.act).toHaveBeenLastCalledWith("r1", "reassign", "lead");
    expect(notices).toEqual(["Fixes of run r1 now go to lead"]);

    runs.act.mockRejectedValueOnce(new Error("run r1 has already ended"));
    asked[0]!.run();
    await tick();
    expect(notices.at(-1)).toBe("Cancel run: run r1 has already ended");

    sessions.set([]);
    expect(find(runMenu(app, run("r1", "waiting")), "Send fixes to").disabled).toBe(true);
  });

  it("removes one run after asking and closes its page", async () => {
    const { app, runs, workspace, views } = fake();
    workspace.open("flows");
    workspace.open("run", { id: "r1" });
    choose(runMenu(app, run("r1", "failed")), "Remove run");
    expect(asked[0]).toMatchObject({
      title: "Remove run",
      message:
        "Remove run r1 of deliver? Its timeline, log and inputs are deleted. Tasks, worktrees and agents it created stay.",
    });
    await asked[0]!.run();
    expect(runs.remove).toHaveBeenCalledWith(["r1"]);
    expect(views()).toEqual(["flows"]);
    expect(notices).toEqual([]);
  });
});

describe("clearing runs", () => {
  it("names how many, and the flow where there is one", () => {
    expect(clearPrompt(12)).toBe(
      "Remove 12 done and cancelled runs? Their timelines, logs and inputs are deleted. Failed runs, and what the runs created, stay.",
    );
    expect(clearPrompt(1, "deliver")).toMatch(/^Remove 1 run of deliver\? Its timeline/);
    expect(clearPrompt(2, "deliver")).toMatch(/^Remove 2 done and cancelled runs of deliver\?/);
  });

  it("removes what it counted, keeps the pages of kept runs and names them", async () => {
    const { app, runs, workspace, views } = fake();
    workspace.open("run", { id: "r2" });
    runs.remove.mockResolvedValueOnce(
      create(RunsRemovedSchema, { removed: ["r1"], kept: [{ id: "r2", reason: "is still cleaning up" }] }),
    );
    confirmClear(app, [run("r1", "done"), run("r2", "cancelled")]);
    expect(asked[0]!.title).toBe("Clear runs");
    await asked[0]!.run();
    expect(runs.remove).toHaveBeenCalledWith(["r1", "r2"]);
    expect(views()).toEqual(["r2"]);
    expect(notices).toEqual(["Removed 1 run. Kept 1: run r2 is still cleaning up."]);
  });

  it("closes pages after a retry of a request whose reply was lost", async () => {
    const { app, runs, workspace } = fake();
    workspace.open("run", { id: "r1" });
    confirmClear(app, [run("r1", "done")]);
    runs.remove.mockRejectedValueOnce(new Error("The connection changed"));
    await expect(asked[0]!.run()).rejects.toThrow("connection");
    expect(workspace.layout.get()).not.toBeNull();
    runs.remove.mockResolvedValueOnce(create(RunsRemovedSchema));
    await asked[0]!.run();
    expect(workspace.layout.get()).toBeNull();
  });

  it("spells out a few reasons and counts the rest", () => {
    const kept = ["a", "b", "c", "d", "e"].map((id) => ({ id, reason: "is still running" }));
    const of = (count: number) => create(RunsRemovedSchema, { kept: kept.slice(0, count) }).kept;
    expect(keptNotice(3, of(0))).toBeNull();
    expect(keptNotice(12, of(1))).toBe("Removed 12 runs. Kept 1: run a is still running.");
    expect(keptNotice(0, of(5))).toBe(
      "Kept 5: run a is still running; run b is still running; run c is still running; and 2 more.",
    );
  });
});

describe("flow menu", () => {
  it("lists what acts on a flow, Delete last and red", () => {
    const { app } = fake();
    const items = flowMenu(app, flow());
    expect(labels(items)).toEqual([
      ["Open", "Open source"],
      ["Start…", "Try…"],
      ["Mode"],
      ["Clear done and cancelled runs"],
      ["Delete flow"],
    ]);
    expect(items.filter(({ danger }) => danger).map(({ label }) => label)).toEqual(["Delete flow"]);
    expect(items.filter(({ disabled }) => disabled)).toEqual([]);
  });

  it("says why Start and Try are off", () => {
    const { app } = fake();
    const off = flowMenu(app, flow({ mode: "off" }));
    expect(find(off, "Start…")).toMatchObject({ disabled: true, tip: "Switch the flow On or to Dry run first." });
    expect(find(off, "Try…").disabled).toBe(false);
    const invalid = flowMenu(app, flow({ valid: false }));
    expect(find(invalid, "Start…").tip).toMatch(/invalid flow cannot run/);
    expect(find(invalid, "Try…")).toMatchObject({ disabled: true, tip: expect.stringMatching(/cannot dry-run/) });
  });

  it("ticks the mode, blocks what the flow may not do, and changes it", async () => {
    const { app, flows } = fake();
    const modes = (fields: Parameters<typeof flow>[0]) => find(flowMenu(app, flow(fields)), "Mode").children!();
    const pending = modes({ mode: "off", approval: "pending" });
    expect(pending.map(({ label, checked, disabled }) => [label, checked, disabled])).toEqual([
      ["Off", true, false],
      ["Dry run", false, false],
      ["On", false, true],
    ]);
    expect(pending[2]!.tip).toMatch(/Approve this flow first/);
    expect(modes({ mode: "on", valid: false }).map(({ disabled }) => disabled)).toEqual([false, true, false]);

    choose(pending, "Off");
    expect(flows.settings).not.toHaveBeenCalled();
    flows.settings.mockRejectedValueOnce(new Error("refused"));
    choose(pending, "Dry run");
    await tick();
    expect(flows.settings).toHaveBeenCalledWith("p1", "deliver", { mode: "dry_run" });
    expect(notices).toEqual(["Change mode: refused"]);
  });

  it("counts the flow's runs afresh before asking to clear them", async () => {
    const { app, runs } = fake();
    choose(flowMenu(app, flow()), "Clear done and cancelled runs");
    await tick();
    expect(runs.read).toHaveBeenCalledWith({ project: "p1", flow: "deliver" });
    expect(asked).toEqual([]);
    expect(notices).toEqual(["No done or cancelled runs of deliver."]);

    runs.read.mockResolvedValueOnce([run("r1", "done"), run("r2", "failed"), run("r3", "cancelled")]);
    choose(flowMenu(app, flow()), "Clear done and cancelled runs");
    await tick();
    expect(asked[0]!.message).toMatch(/^Remove 2 done and cancelled runs of deliver\?/);
    await asked[0]!.run();
    expect(runs.remove).toHaveBeenCalledWith(["r1", "r3"]);

    runs.read.mockRejectedValueOnce(new Error("offline"));
    choose(flowMenu(app, flow()), "Clear done and cancelled runs");
    await tick();
    expect(notices.at(-1)).toBe("Clear runs: offline");
  });

  it("deletes after asking, closing the flow's page unless it holds a draft", async () => {
    const { app, flows, workspace, views } = fake();
    expect(find(flowMenu(app, flow({ liveRuns: 1 })), "Delete flow")).toMatchObject({
      disabled: true,
      tip: "Cancel its live runs first.",
    });
    workspace.open("flows");
    const page = workspace.open("flow", { project: "p1", name: "deliver" });
    choose(flowMenu(app, flow()), "Delete flow");
    expect(asked[0]).toMatchObject({
      title: "Delete flow",
      message:
        "Delete flow deliver of Shop and its tests? This cannot be undone. Flows that load deliver.star stop working. Its past runs stay until you remove them.",
    });
    const guard = vi.fn(() => false);
    workspace.closeGuards.set(page, guard);
    await asked[0]!.run();
    expect(flows.remove).toHaveBeenCalledWith("p1", "deliver");
    expect(views()).toEqual(["flows", "flow"]);
    expect(guard).not.toHaveBeenCalled();

    workspace.closeGuards.clear();
    await asked[0]!.run();
    expect(views()).toEqual(["flows"]);
  });

  it("asks an open page for its source each time", () => {
    const { app, workspace } = fake();
    choose(flowMenu(app, flow()), "Open");
    const props = () => groups(workspace.layout.get()!)[0]!.panes[0]!.props;
    choose(flowMenu(app, flow()), "Open source");
    const first = props();
    expect(first.tab).toBe("source");
    choose(flowMenu(app, flow()), "Open source");
    expect(props().tab).toBe("source");
    expect(props().nav).not.toBe(first.nav);
  });
});
