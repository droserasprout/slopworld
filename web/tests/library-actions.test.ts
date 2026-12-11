import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AppContext } from "../src/app/context";
import type { LibraryItem } from "../src/protocol/gen/slopworld_pb";
import type { LibraryTarget } from "../src/sidebar/library/libraryModel";
import type { MenuItem } from "../src/ui/kit/overlay";

const ui = vi.hoisted(() => ({
  fail: vi.fn(),
  openMenu: vi.fn(),
  confirmDialog: vi.fn(),
  writeClipboard: vi.fn(),
  openHostShell: vi.fn(),
  openAgentFromTemplate: vi.fn(),
  openTemplateEditor: vi.fn(),
  openTerminal: vi.fn(),
  editProject: vi.fn(),
  deleteProjectDialog: vi.fn(),
  presetRequest: { set: vi.fn() },
  openSettings: vi.fn(),
  editLibraryItem: vi.fn(),
}));
vi.mock("../src/ui/kit/failure", () => ui);
vi.mock("../src/ui/kit/overlay", () => ui);
vi.mock("../src/ui/kit/prompts", () => ui);
vi.mock("../src/platform/clipboard", () => ui);
vi.mock("../src/views/agents/SessionDialogs", () => ui);
vi.mock("../src/views/agents/SessionEditor", () => ui);
vi.mock("../src/views/agents/sessionUi", () => ui);
vi.mock("../src/views/projects/ProjectEditor", () => ui);
vi.mock("../src/views/projects/ProjectsView", () => ui);
vi.mock("../src/views/settings/PresetEditor", () => ui);
vi.mock("../src/views/settings/SettingsView", () => ui);
vi.mock("../src/views/library/LibraryEditor", () => ui);

import { openRowMenu, primaryAction, runItem, secondaryAction } from "../src/views/library/libraryActions";

function setup() {
  const library = {
    run: vi.fn(async () => "started"),
    runTimer: vi.fn(async () => {}),
    save: vi.fn(async () => {}),
    remove: vi.fn(async () => {}),
    temporaryRoot: { value: { get: () => "/tmp/lib" } },
  };
  const launchCatalog = { removeTemplate: vi.fn(async () => {}), removePreset: vi.fn(async () => {}) };
  const sessions = {
    waitForSession: vi.fn(async (_generation: number, name: string) => ({ name })),
    shell: vi.fn(async () => ({ name: "shell" })),
  };
  const projects = {
    removeWorktree: vi.fn(async () => {}),
    catalog: { value: { get: () => [{ project: { name: "p", dir: "/p" } }, { project: { name: "q", dir: "/q" } }] } },
  };
  const hub = { generation: 1, connected: true, transport: { kind: "browser" } };
  const app = { hub, services: { library, launchCatalog, sessions, projects } } as unknown as AppContext;
  return { app, hub, library, launchCatalog, sessions, projects };
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
const item = (props: Record<string, unknown>) => ({ name: "it", ...props }) as unknown as LibraryItem;
const target = (value: Record<string, unknown>) => value as unknown as LibraryTarget;
/** The last menu opened. */
const menu = (): MenuItem[] => ui.openMenu.mock.lastCall![2];
const choose = (items: readonly MenuItem[], label: string) => items.find((each) => each.label === label)!.run!();
const confirm = () => ui.confirmDialog.mock.lastCall![1]();

beforeEach(() => void vi.resetAllMocks());

describe("running a Library entry", () => {
  it("opens the terminal of the session it started", async () => {
    const { app, library } = setup();
    runItem(app, item({ kind: "shell", project: "p" }));
    await settle();
    expect(library.run).toHaveBeenCalledWith("it", { project: "p", temp: false });
    expect(ui.openTerminal).toHaveBeenCalledWith(app, "started");
  });

  it("runs in a temporary project without naming one", async () => {
    const { app, library } = setup();
    runItem(app, item({ kind: "shell", project: "p", link: "temp" }));
    expect(library.run).toHaveBeenCalledWith("it", { project: undefined, temp: true });
  });

  it("asks where first when the entry says so", async () => {
    const { app, library } = setup();
    runItem(app, item({ kind: "shell", link: "ask" }));
    expect(library.run).not.toHaveBeenCalled();
    expect(menu().map(({ label }) => label)).toEqual(["p  -  /p", "q  -  /q", "A temporary project under /tmp/lib"]);
    menu()[1]!.run!();
    expect(library.run).toHaveBeenLastCalledWith("it", { project: "q", temp: false });
    menu()[2]!.run!();
    expect(library.run).toHaveBeenLastCalledWith("it", { project: undefined, temp: true });
  });

  it("does nothing with reusable text", () => {
    const { app, library } = setup();
    runItem(app, item({ kind: "prompt", text: "hi" }));
    expect(library.run).not.toHaveBeenCalled();
  });

  it("reports a failed run and opens nothing after the connection was replaced", async () => {
    const { app, hub, library } = setup();
    library.run.mockRejectedValueOnce(new Error("no"));
    runItem(app, item({ kind: "shell" }));
    await settle();
    expect(ui.fail).toHaveBeenLastCalledWith("Run 'it'", expect.any(Error));
    runItem(app, item({ kind: "shell" }));
    hub.generation++;
    await settle();
    expect(ui.fail).toHaveBeenCalledTimes(2);
    expect(ui.openTerminal).not.toHaveBeenCalled();
  });
});

describe("Library row menus", () => {
  it("toggles a timer from its current state", async () => {
    const { app, library } = setup();
    const timer = item({ kind: "timer", timer: { enabled: true, trigger: "startup" } });
    openRowMenu(app, target({ kind: "item", item: timer }), { x: 1, y: 2 });
    expect(menu().map(({ label }) => label)).toEqual(["Run now", "Disable", "Edit", "Duplicate", "Delete"]);
    choose(menu(), "Disable");
    expect(library.save).toHaveBeenCalledWith(
      expect.objectContaining({ timer: expect.objectContaining({ enabled: false }) }),
      "it",
    );
    library.runTimer.mockRejectedValueOnce(new Error("no"));
    choose(menu(), "Run now");
    await settle();
    expect(ui.fail).toHaveBeenCalledWith("Run now", expect.any(Error));
  });

  it("deletes an entry only once confirmed", () => {
    const { app, library } = setup();
    openRowMenu(app, target({ kind: "item", item: item({ kind: "prompt" }) }));
    expect(menu().map(({ label }) => label)).toEqual(["Edit", "Duplicate", "Delete"]);
    choose(menu(), "Delete");
    expect(library.remove).not.toHaveBeenCalled();
    confirm();
    expect(library.remove).toHaveBeenCalledWith("it");
  });

  it("offers a project choice for entries that ask", () => {
    const { app } = setup();
    openRowMenu(app, target({ kind: "item", item: item({ kind: "shell", link: "ask" }) }));
    const choices = menu().find(({ label }) => label === "Choose a project")!.children as () => MenuItem[];
    expect(choices()).toHaveLength(3);
  });

  it("never offers to remove the main worktree and not an attached one", () => {
    const { app, projects } = setup();
    const row = (id: string, attachments: string[]) => {
      const tree = { id, name: `tree-${id}`, attachments };
      openRowMenu(app, target({ kind: "worktree", project: "p", tree }));
      return menu().find(({ label }) => label === "Remove");
    };
    expect(row("main", [])).toBeUndefined();
    expect(row("w1", ["agent"])).toMatchObject({ disabled: true, tip: "Attached: agent" });
    const free = row("w2", [])!;
    expect(free.disabled).toBe(false);
    free.run!();
    expect(projects.removeWorktree).not.toHaveBeenCalled();
    confirm();
    expect(projects.removeWorktree).toHaveBeenCalledWith("p", "w2");
  });

  it("removes a template only once confirmed", () => {
    const { app, launchCatalog } = setup();
    const template = { name: "t" };
    openRowMenu(app, target({ kind: "template", template }));
    choose(menu(), "Delete");
    expect(launchCatalog.removeTemplate).not.toHaveBeenCalled();
    confirm();
    expect(launchCatalog.removeTemplate).toHaveBeenCalledWith(template);
  });

  it("acts on projects, and has no menu for presets", () => {
    const { app } = setup();
    const value = { name: "p", dir: "/p" };
    openRowMenu(app, target({ kind: "project", project: value }));
    choose(menu(), "Duplicate");
    expect(ui.editProject).toHaveBeenLastCalledWith(value, undefined, "general", true);
    choose(menu(), "Manage worktrees");
    expect(ui.editProject).toHaveBeenLastCalledWith(value, undefined, "worktrees");
    choose(menu(), "Terminal (host)");
    expect(ui.openHostShell).toHaveBeenLastCalledWith(app, "p");
    ui.openMenu.mockClear();
    openRowMenu(app, target({ kind: "sandbox", preset: { name: "s" } }));
    expect(ui.openMenu).not.toHaveBeenCalled();
  });
});

describe("Library detail buttons", () => {
  it("run what runs and edit what does not", () => {
    const { app, library } = setup();
    primaryAction(app, target({ kind: "item", item: item({ kind: "shell" }) }));
    expect(library.run).toHaveBeenCalledTimes(1);
    const text = item({ kind: "prompt", text: "hi" });
    primaryAction(app, target({ kind: "item", item: text }));
    expect(ui.editLibraryItem).toHaveBeenLastCalledWith(text);
  });

  it("copy a prompt's text as the second choice, and edit what runs", async () => {
    const { app } = setup();
    ui.writeClipboard.mockRejectedValue(new Error("denied"));
    secondaryAction(app, target({ kind: "item", item: item({ text: "hi" }) }));
    expect(ui.writeClipboard).toHaveBeenCalledWith("browser", "clipboard", "hi");
    await settle();
    expect(ui.fail).toHaveBeenCalledWith("Copy text", expect.any(Error));
    const script = item({ kind: "shell" });
    secondaryAction(app, target({ kind: "item", item: script }));
    expect(ui.editLibraryItem).toHaveBeenLastCalledWith(script);
  });

  it("open a worktree's shell and its project", async () => {
    const { app, sessions } = setup();
    const row = target({ kind: "worktree", project: "p", tree: { id: "w", name: "w", attachments: [] } });
    primaryAction(app, row);
    await settle();
    expect(sessions.shell).toHaveBeenCalledWith("p", "w");
    expect(ui.openTerminal).toHaveBeenCalledWith(app, "shell");
    secondaryAction(app, row);
    expect(ui.editProject).toHaveBeenLastCalledWith({ name: "p", dir: "/p" }, undefined, "worktrees");
  });

  it.each([
    ["sandbox", "sandbox_presets", "sandbox"],
    ["app", "app_presets", "apps"],
  ])("edit and remove a %s preset", async (kind, collection, page) => {
    const { app, launchCatalog } = setup();
    primaryAction(app, target({ kind, preset: { name: "x" } }));
    expect(ui.presetRequest.set).toHaveBeenCalledWith({ kind: collection, name: "x" });
    expect(ui.openSettings).toHaveBeenCalledWith(app, page);
    launchCatalog.removePreset.mockRejectedValue(new Error("no"));
    for (const [source, action] of [
      ["override", "Reset"],
      ["user", "Remove"],
    ]) {
      secondaryAction(app, target({ kind, preset: { name: "x", source } }));
      expect(ui.confirmDialog.mock.lastCall![0]).toMatch(new RegExp(`^${action}`));
      confirm();
      await settle();
      expect(launchCatalog.removePreset).toHaveBeenLastCalledWith(collection, "x");
      expect(ui.fail).toHaveBeenLastCalledWith(action, expect.any(Error));
    }
  });
});
