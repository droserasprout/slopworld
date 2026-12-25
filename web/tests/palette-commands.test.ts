import { create, type MessageInitShape } from "@bufbuild/protobuf";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AppContext } from "../src/app/context";
import { Value } from "../src/hub/value";
import { SessionViewSchema, type Task, TaskSchema } from "../src/protocol/gen/slopworld_pb";
import { type FlatRow, sessionOrder } from "../src/sidebar/tree/nodes";
import type { Command, CommandChoice } from "../src/workspace/commands";
import { Workspace } from "../src/workspace/workspace";

const ui = vi.hoisted(() => ({
  fail: vi.fn(),
  confirmDialog: vi.fn(),
  showAlert: vi.fn(),
  confirmSubmission: vi.fn(),
  openSessionEditor: vi.fn(),
  openNewAgent: vi.fn(),
  openAgentFromTemplate: vi.fn(),
  openTemplateEditor: vi.fn(),
  openWorkerDialog: vi.fn(),
  openHostShell: vi.fn(),
  openLabelDialog: vi.fn(),
  openPaletteAt: vi.fn(),
}));
vi.mock("../src/ui/kit/failure", () => ui);
vi.mock("../src/ui/kit/prompts", () => ui);
vi.mock("../src/ui/CommandPalette", async (original) => ({
  ...(await original<object>()),
  openPaletteAt: ui.openPaletteAt,
}));
vi.mock("../src/views/agents/SessionEditor", () => ui);
vi.mock("../src/views/agents/SessionDialogs", () => ui);
vi.mock("../src/views/agents/TaskDialogs", () => ui);
vi.mock("../src/terminal/commands", () => ({ terminalCommands: () => [] }));
vi.mock("../src/views/jukebox/jukeboxCommands", () => ({ jukeboxCommands: () => [] }));

import { workspaceCommands } from "../src/app/commands";
import { currentProject, newEntries } from "../src/app/creation";
import { registerScreens } from "../src/views/screens";

type SessionInit = Exclude<MessageInitShape<typeof SessionViewSchema>, { $typeName: string }>;

const agent = (name: string, state: "working" | "idle" | "down", init: SessionInit = {}) =>
  create(SessionViewSchema, {
    name,
    project: "p",
    launch: { agent: "claude", resumeSupported: true, stateId: name },
    runtime: { alive: state !== "down", state },
    ...init,
  });

function setup() {
  const sessions = new Value([
    agent("busy", "working"),
    agent("waiting", "idle"),
    agent("busy2", "working"),
    agent("stopped", "down"),
    agent("errand", "idle", { ephemeral: true }),
  ]);
  const layers = new Value<{ device: Record<string, unknown>; shared: object }>({ device: {}, shared: {} });
  const preferences = {
    layers,
    set: (_: string, key: string, value: unknown) =>
      layers.set({ ...layers.get(), device: { ...layers.get().device, [key]: value } }),
  };
  const tasks = new Value<Task[]>([]);
  const workspace = new Workspace(() => true);
  const rows = new Value<readonly { node: object; depth: number }[]>([
    { node: { kind: "session", id: "s:waiting", name: "waiting", kids: [] }, depth: 0 },
    { node: { kind: "project", id: "project:p", project: "p", kids: [] }, depth: 0 },
  ]);
  const hub = { sessions, transport: { kind: "browser" }, reconnect: vi.fn(), refreshSessions: vi.fn(), generation: 1 };
  const act = vi.fn(async () => undefined);
  const app = {
    hub,
    workspace,
    commands: { run: vi.fn() },
    sidebar: {
      history: { canBack: false, canForward: true },
      navigation: { last: () => undefined as string | undefined },
      agentRows: () => rows.get(),
      sessionOrder: () => sessionOrder(rows.get() as unknown as FlatRow[]),
      focusedSession: () => workspace.focusedPane()?.props.session,
      treeSession: new Value<string | undefined>(undefined),
      stepSession: vi.fn(),
      stepFile: vi.fn(),
      selectPosition: vi.fn(),
      back: vi.fn(),
      forward: vi.fn(),
    },
    services: {
      preferences,
      sessions: {
        list: () => sessions.get(),
        find: (name: string) => sessions.get().find((each) => each.name === name),
        busy: () => false,
        action: act,
      },
      projects: {
        catalog: { value: new Value([{ project: { name: "p", dir: "/p" } }, { project: { name: "hidden" } }]) },
        projectVisibility: () => (name: string) => name !== "hidden",
        hasCurrentCatalog: () => true,
        knownScopes: new Value([{ key: "k", label: "p / topic", root: "/p/.worktrees/topic" }]),
      },
      launchCatalog: { templates: { value: new Value([{ name: "Zed" }, { name: "alpha" }]) } },
      tasks: {
        feed: { value: tasks, refresh: vi.fn(async () => {}) },
        find: (id: string) => tasks.get().find((task) => task.id === id),
        update: vi.fn(async () => {}),
        cancelMany: vi.fn(async () => {}),
        removeMany: vi.fn(async () => {}),
      },
      library: { items: { value: new Value([]) } },
    },
  };
  const commands = workspaceCommands(app as unknown as AppContext);
  const command = (id: string): Command => {
    const found = commands.find((each) => each.id === id);
    if (!found) throw new Error(`no command ${id}`);
    return found;
  };
  const labels = (id: string) => command(id).children!().map(({ label }) => label);
  return { app, workspace, sessions, layers, tasks, rows, hub, act, command, labels };
}

const task = (id: string, init: Exclude<MessageInitShape<typeof TaskSchema>, { $typeName: string }> = {}) =>
  create(TaskSchema, { id, from: "busy", to: "host", status: "accepted", body: `do ${id}`, ...init });
const choose = (choices: readonly CommandChoice[], start: string) =>
  choices.find(({ label }) => label.startsWith(start))!;
const shown = (workspace: Workspace) => workspace.focusedPane()?.props.session;

beforeEach(() => void vi.resetAllMocks());

describe("agent pickers", () => {
  it("list saved agents in the states the action fits", () => {
    const { labels } = setup();
    const live = ["busy  (working)  -  p", "waiting  (idle)  -  p", "busy2  (working)  -  p"];
    expect(labels("agent.stop")).toEqual(live);
    expect(labels("agent.start")).toEqual(["stopped  (down)  -  p"]);
    expect(labels("agent.resume")).toEqual(["stopped  (down)  -  p"]);
    expect(labels("agent.delete")).toHaveLength(4);
  });

  it("say when nothing fits", () => {
    const { sessions, command } = setup();
    sessions.set([]);
    const [only] = command("agent.stop").children!();
    expect(only!.label).toBe("(no agents in that state)");
    expect(only!.enabled!()).toBe(false);
  });

  it("act on the agent as it stands when chosen", () => {
    const { sessions, command, act } = setup();
    const choice = choose(command("agent.stop").children!(), "busy ");
    choice.run!();
    expect(act).toHaveBeenLastCalledWith(expect.objectContaining({ name: "busy" }), "stop");
    sessions.set([agent("busy", "down")]);
    choice.run!();
    sessions.set([agent("busy", "idle", { launch: { agent: "claude", stateId: "another" } })]);
    choice.run!();
    expect(act).toHaveBeenCalledTimes(1);
    expect(ui.fail).toHaveBeenCalledTimes(2);
  });

  it("open the palette at their level when run from a key", () => {
    const { command } = setup();
    command("agent.stop").run();
    expect(ui.openPaletteAt.mock.lastCall![1]).toMatchObject({ title: "Agent: Stop", command: "agent.stop" });
  });
});

describe("task pickers", () => {
  it("offer only what each task allows", () => {
    const { tasks, labels } = setup();
    expect(labels("task.open")).toEqual(["(no tasks)"]);
    tasks.set([task("in"), task("out", { from: "host", to: "busy" }), task("closed", { status: "done" })]);
    const ids = (id: string) => labels(id).map((label) => label.split("  -  ").at(-1));
    expect(ids("task.open")).toEqual(["in", "out", "closed"]);
    expect(ids("task.cancel")).toEqual(["in", "out"]);
    expect(ids("task.remove")).toEqual(["closed"]);
    expect(ids("task.status")).toEqual(["in"]);
  });

  it("open a task in the pane that already shows one", () => {
    const { tasks, command, workspace } = setup();
    tasks.set([task("a"), task("b")]);
    for (const choice of command("task.open").children!()) choice.run!();
    expect(workspace.focusedPane()!.props.id).toBe("b");
    const root = workspace.layout.get()!;
    expect(root.kind === "group" && root.panes).toHaveLength(1);
  });

  it("cancel and remove only once confirmed, warning about workers", () => {
    const { app, tasks, command } = setup();
    tasks.set([task("w", { worker: { session: "x" } }), task("closed", { status: "failed" })]);
    command("task.cancel").children!()[0]!.run!();
    expect(ui.confirmDialog.mock.lastCall![0]).toContain("does not stop its process");
    expect(app.services.tasks.cancelMany).not.toHaveBeenCalled();
    ui.confirmDialog.mock.lastCall![1]();
    expect(app.services.tasks.cancelMany).toHaveBeenCalledWith(["w"]);
    command("task.remove").children!()[0]!.run!();
    ui.confirmDialog.mock.lastCall![1]();
    expect(app.services.tasks.removeMany).toHaveBeenCalledWith(["closed"]);
  });

  it("set a status, unless the task closed behind the open palette", () => {
    const { app, tasks, command } = setup();
    tasks.set([task("a")]);
    const level = choose(command("task.status").children!(), "do a").children!;
    const statuses = level();
    expect(choose(statuses, "accepted").enabled!()).toBe(false);
    choose(statuses, "working").run!();
    expect(app.services.tasks.update).toHaveBeenCalledWith("a", "working", "");
    tasks.set([task("a", { status: "canceled" })]);
    choose(statuses, "done").run!();
    expect(ui.fail).toHaveBeenCalledTimes(1);
    expect(app.services.tasks.update).toHaveBeenCalledTimes(1);
    expect(level()[0]!.enabled!()).toBe(false);
  });
});

describe("session navigation", () => {
  it("goes around the working sessions", () => {
    const { command, workspace, sessions } = setup();
    const next = () => {
      command("session.next.working").run();
      return shown(workspace);
    };
    expect([next(), next(), next()]).toEqual(["busy", "busy2", "busy"]);
    sessions.set([agent("busy", "idle")]);
    expect(next()).toBe("busy");
  });

  it("F12 closes a focused terminal, else shows the last visited live session", () => {
    const { app, command, workspace } = setup();
    const toggle = () => command("workspace.terminal").run();
    toggle();
    expect(shown(workspace)).toBe("waiting");
    toggle();
    expect(workspace.layout.get()).toBeNull();
    app.sidebar.navigation.last = () => "busy2";
    toggle();
    expect(shown(workspace)).toBe("busy2");
    workspace.close();
    app.sidebar.navigation.last = () => "stopped";
    toggle();
    expect(shown(workspace)).toBe("waiting");
  });

  it("opens another running session beside the focused one", () => {
    const { command, workspace, rows } = setup();
    const beside = command("terminal.open-beside");
    expect(beside.enabled!()).toBe(false);
    workspace.open("terminal", { session: "waiting" });
    expect(beside.children!()[0]!.label).toBe("(no other sessions or viewers)");
    rows.set(
      ["busy", "stopped", "waiting"].map((name) => ({
        node: { kind: "session", id: `s:${name}`, name, kids: [] },
        depth: 0,
      })),
    );
    const choices = beside.children!();
    expect(choices.map(({ label, detail }) => [label, detail])).toEqual([["busy", "working"]]);
    choices[0]!.run!();
    expect(shown(workspace)).toBe("busy");
    expect(workspace.layout.get()!.kind).toBe("split");
  });

  it("moves an open viewer beside the focused terminal", () => {
    const { command, workspace } = setup();
    const beside = command("terminal.open-beside");
    const terminal = workspace.open("terminal", { session: "waiting" });
    const reader = workspace.open("reader", { scope: "k", path: "src/notes.md" });
    workspace.focus(terminal);
    expect(workspace.layout.get()!.kind).toBe("group");
    const choices = beside.children!();
    expect(choices.map(({ label, detail }) => [label, detail])).toEqual([["notes.md", "p / topic"]]);
    choices[0]!.run!();
    const layout = workspace.layout.get()!;
    expect(layout.kind).toBe("split");
    expect(workspace.focused.get()).toBe(reader);
  });

  it("opens a session or moves a viewer below the focused terminal", () => {
    const { command, workspace, rows } = setup();
    const below = command("terminal.open-below");
    workspace.open("terminal", { session: "waiting" });
    rows.set(
      ["busy", "waiting"].map((name) => ({
        node: { kind: "session", id: `s:${name}`, name, kids: [] },
        depth: 0,
      })),
    );
    below.children!()[0]!.run!();
    const layout = workspace.layout.get()!;
    expect(layout.kind === "split" && layout.direction).toBe("column");
  });

  it("moves a session already open in another tab into the split", () => {
    const { command, workspace, rows } = setup();
    const busy = workspace.open("terminal", { session: "busy" });
    workspace.open("terminal", { session: "waiting" });
    expect(workspace.layout.get()!.kind).toBe("group");
    rows.set(
      ["busy", "waiting"].map((name) => ({
        node: { kind: "session", id: `s:${name}`, name, kids: [] },
        depth: 0,
      })),
    );
    command("terminal.open-below").children!()[0]!.run!();
    const layout = workspace.layout.get()!;
    expect(layout.kind === "split" && layout.direction).toBe("column");
    expect(workspace.focused.get()).toBe(busy);
  });
});

describe("view commands", () => {
  it("fold and unfold the tree's projects", () => {
    const { command, rows } = setup();
    const [fold, unfold] = [command("view.fold-all"), command("view.unfold-all")];
    expect([fold.enabled!(), unfold.enabled!()]).toEqual([true, false]);
    fold.run();
    expect([fold.enabled!(), unfold.enabled!()]).toEqual([false, true]);
    unfold.run();
    expect(fold.enabled!()).toBe(true);
    rows.set([]);
    expect([fold.enabled!(), unfold.enabled!()]).toEqual([false, false]);
  });

  it("refresh the shown screen, else the agents", () => {
    const { app, workspace, command } = setup();
    const refresh = vi.fn();
    registerScreens([
      {
        id: "code",
        title: "Code",
        command: "sidebar.files",
        keys: [],
        shows: ({ view }) => view === "browse",
        toggle: () => {},
        refresh,
      },
    ]);
    const code = workspace.open("browse");
    command("view.refresh-sidebar").run();
    expect(refresh).toHaveBeenCalledTimes(1);
    expect(command("view.dotfiles").enabled!()).toBe(true);
    workspace.close(code);
    command("view.refresh-sidebar").run();
    expect(refresh).toHaveBeenCalledTimes(1);
    expect(app.commands.run).toHaveBeenCalledWith("agents.refresh");
    expect(command("view.dotfiles").enabled!()).toBe(false);
  });

  it("toggle device preferences and zoom", () => {
    const { layers, command } = setup();
    command("view.dotfiles").run();
    expect(layers.get().device.sidebarHiddenFiles).toBe(true);
    command("view.dotfiles").run();
    expect(layers.get().device.sidebarHiddenFiles).toBe(false);
    command("view.zoom-in").run();
    command("view.zoom-in").run();
    expect(layers.get().device.uiScale).toBe(1.1);
  });

  it("F9 shows the Open list, and folds it while Code is shown", () => {
    const { layers, workspace, command } = setup();
    const folded = () => (layers.get().device.sidebarFolds as string[] | undefined) ?? [];
    command("sidebar.files.toggle").run();
    expect(workspace.focusedPane()?.view).toBe("browse");
    expect(folded()).toEqual([]);
    command("sidebar.files.toggle").run();
    expect(folded()).toEqual(["section:open"]);
    command("sidebar.files.toggle").run();
    expect(folded()).toEqual([]);
  });

  it("offer the developer tools only in the desktop app", () => {
    const { command } = setup();
    expect(() => command("window.devtools")).toThrow();
  });
});

describe("Add…", () => {
  const level = (choices: readonly CommandChoice[], label: string) => choose(choices, label).children!();

  it("lists templates by name, then a custom agent", () => {
    const add = setup().command("workspace.add").children!();
    expect(level(add, "Agent").map(({ label }) => label)).toEqual(["alpha", "Zed", "", "Custom"]);
    level(add, "Agent")[0]!.run!();
    expect(ui.openAgentFromTemplate).toHaveBeenCalledWith({ name: "alpha" });
  });

  it("offers the projects the filter shows", () => {
    const { app, command } = setup();
    const add = command("workspace.add").children!();
    expect(level(add, "Worker").map(({ label }) => label)).toEqual(["p"]);
    expect(level(add, "Host shell").map(({ label }) => label)).toEqual(["~", "p"]);
    level(add, "Worker")[0]!.run!();
    expect(ui.openWorkerDialog).toHaveBeenCalledWith("p");
    app.services.projects.catalog.value.set([]);
    expect(level(add, "Worker")[0]!.enabled!()).toBe(false);
  });
});

describe("New", () => {
  const pick = (entries: ReturnType<typeof newEntries>, label: string) => entries.find((e) => e.label === label)!;

  it("keeps the templates under Agent, numbered, and starts an agent in its project", () => {
    const { app } = setup();
    const keyed = (entries: ReturnType<typeof newEntries>) =>
      entries.flatMap(({ label, chord }) => (chord ? [`${chord} ${label}`] : []));
    const top = newEntries(app as unknown as AppContext, "p");
    expect(keyed(top)).toEqual(["A Agent", "W Worker", "S Host shell", "P Project…"]);
    const entries = pick(top, "Agent").children!();
    expect(keyed(entries)).toEqual(["1 alpha", "2 Zed", "C Custom…"]);
    pick(entries, "alpha").run!();
    expect(ui.openNewAgent).toHaveBeenLastCalledWith("p", { name: "alpha" });
    pick(entries, "Custom…").run!();
    expect(ui.openNewAgent).toHaveBeenLastCalledWith("p");
  });

  it("starts in the focused session's project, else the first shown", () => {
    const { app, workspace, sessions } = setup();
    const context = app as unknown as AppContext;
    app.services.projects.catalog.value.set([
      { project: { name: "a", dir: "/a" } },
      { project: { name: "p", dir: "/p" } },
    ]);
    expect(currentProject(context)).toBe("a");
    workspace.open("terminal", { session: "busy" });
    expect(currentProject(context)).toBe("p");
    sessions.set([agent("busy", "working", { project: "hidden" })]);
    expect(currentProject(context)).toBe("a");
  });

  it("offers a worker to the focused agent, or to a focused worker's parent, that may have one", () => {
    const { app, workspace, sessions } = setup();
    const context = app as unknown as AppContext;
    const worker = (project: string) => pick(newEntries(context, project), "Worker");
    sessions.set([
      agent("lead", "idle", { launch: { agent: "claude", permissions: { spawn: "project" } } }),
      agent("hand", "idle", { worker: { enabled: true, parent: "lead" } }),
      agent("alone", "idle", { launch: { agent: "claude", permissions: { spawn: "deny" } } }),
    ]);
    workspace.open("terminal", { session: "hand" });
    expect(worker("p").detail).toBe("for lead");
    expect(worker("other").detail).toBe("in other");
    workspace.open("terminal", { session: "alone" });
    expect(worker("p").detail).toBe("in p");
    expect(worker("").enabled!()).toBe(false);
  });
});
