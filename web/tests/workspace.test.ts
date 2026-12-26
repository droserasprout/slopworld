import { afterEach, describe, expect, it, vi } from "vitest";
import type { PreferencesService } from "../src/app/services/preferences";
import { Value } from "../src/hub/value";
import { narrowScreen } from "../src/platform/narrow";
import { findPane, findView, groups, type LayoutNode } from "../src/workspace/layout";
import { Workspace } from "../src/workspace/workspace";

function memoryStorage(): Storage {
  const items = new Map<string, string>();
  return {
    getItem: (key: string) => items.get(key) ?? null,
    setItem: (key: string, value: string) => void items.set(key, value),
    removeItem: (key: string) => void items.delete(key),
    clear: () => items.clear(),
    key: () => null,
    get length() {
      return items.size;
    },
  };
}

function preferences(device: Record<string, unknown> = {}) {
  const layers = new Value({ shared: {}, device });
  const set = vi.fn((_layer: string, key: string, value: unknown) =>
    layers.set({ shared: {}, device: { ...layers.get().device, [key]: value } }),
  );
  return { layers, set } as unknown as PreferencesService & { set: typeof set };
}

describe("workspace store", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("focuses the closed pane's group neighbor, else the first group", () => {
    const workspace = new Workspace(() => true);
    const a = workspace.open("t", { n: "a" });
    const b = workspace.open("t", { n: "b" });
    const c = workspace.open("t", { n: "c" }, { side: "right" });
    workspace.focus(b);
    workspace.close(b);
    expect(workspace.focused.get()).toBe(a);
    workspace.focus(c);
    workspace.close(c);
    expect(workspace.focused.get()).toBe(a);
    workspace.close(a);
    expect(workspace.layout.get()).toBeNull();
    expect(workspace.focused.get()).toBeNull();
  });

  it("returns from Settings to the pane used before it", () => {
    const workspace = new Workspace(() => true);
    const a = workspace.open("t", { n: "a" });
    workspace.open("t", { n: "b" });
    workspace.open("t", { n: "c" }, { side: "right" });
    workspace.focus(a);
    const settings = workspace.open("settings");
    workspace.close(settings);
    expect(workspace.focused.get()).toBe(a);
    expect(groups(workspace.layout.get()!)[0]!.active).toBe(a);

    // A pane closed meanwhile is skipped for the one before it.
    const b = findView(workspace.layout.get()!, "t", { n: "b" })!.id;
    workspace.focus(b);
    workspace.focus(a);
    const board = workspace.open("board");
    workspace.close(a);
    workspace.close(board);
    expect(workspace.focused.get()).toBe(b);
  });

  it("does not bring up Settings left behind a pane that closes", () => {
    const workspace = new Workspace(() => true);
    const a = workspace.open("t", { n: "a" });
    const b = workspace.open("t", { n: "b" });
    const settings = workspace.open("settings");
    workspace.focus(a);
    workspace.focus(b);
    workspace.close(b);
    expect(workspace.focused.get()).toBe(a);
    workspace.close(a);
    expect(workspace.focused.get()).toBe(settings);
  });

  it("ignores a resize whose sizes do not match the split", () => {
    const workspace = new Workspace(() => true);
    workspace.open("t");
    workspace.open("t", {}, { side: "right" });
    const before = workspace.layout.get()!;
    if (before.kind !== "split") throw new Error("expected a split");
    workspace.resize(before.id, [1]);
    expect(workspace.layout.get()).toEqual(before);
    workspace.resize(before.id, [3, 1]);
    const after = workspace.layout.get()!;
    expect(after.kind === "split" && after.sizes).toEqual([0.75, 0.25]);
  });

  it("restores focus from this browser's cache, not from the device overlay", () => {
    vi.stubGlobal("localStorage", memoryStorage());
    const first = new Workspace(() => true);
    const a = first.open("t", { n: "a" });
    const b = first.open("t", { n: "b" }, { side: "right" });
    first.focus(a);

    const synced = new Workspace(() => true, preferences({ workspace: { focused: b, active: {} } }));
    synced.restore();
    expect(synced.focused.get()).toBe(a);
    expect(groups(synced.layout.get()!).map((g) => g.panes[0]!.props.n)).toEqual(["a", "b"]);

    const remote = preferences({ workspace: { sidebarVisible: true } });
    const live = new Workspace(() => true, remote);
    live.restore();
    remote.layers.set({ shared: {}, device: { workspace: { focused: b, active: {}, sidebarVisible: false } } });
    expect(live.focused.get()).toBe(a);
    expect(live.sidebarVisible.get()).toBe(false);
  });

  it("falls back to the first pane when the cached focus names no pane", () => {
    vi.stubGlobal("localStorage", memoryStorage());
    const first = new Workspace(() => true);
    const a = first.open("t", { n: "a" });
    first.open("t", { n: "b" }, { side: "right" });
    const cached = JSON.parse(localStorage.getItem("slopworld.workspace.v1")!);
    localStorage.setItem("slopworld.workspace.v1", JSON.stringify({ ...cached, overlay: { focused: "gone" } }));

    const stale = new Workspace(() => true, preferences());
    stale.restore();
    expect(stale.focused.get()).toBe(a);
    expect(findPane(stale.layout.get()!, a)).not.toBeNull();
  });
});

function devicePreferences(device: Record<string, unknown> = {}) {
  const layers = new Value({ shared: {}, device });
  const set = vi.fn((_scope: string, key: string, value: unknown) => {
    layers.set({ shared: {}, device: { ...layers.get().device, [key]: value } });
  });
  return { preferences: { layers, set } as unknown as PreferencesService, set };
}

const views = (layout: LayoutNode | null) => (layout ? groups(layout).map((g) => g.panes.map((p) => p.view)) : []);
const activeOf = (layout: LayoutNode | null) => (layout ? groups(layout).map((g) => g.active) : []);

function cachedLayout() {
  const workspace = new Workspace(() => true);
  workspace.restore();
  const editor = workspace.open("editor", { path: "a.ts" });
  const reader = workspace.open("reader", { path: "b.md" });
  const terminal = workspace.open("terminal", { session: "agent" }, { side: "right" });
  return { workspace, editor, reader, terminal };
}

describe("workspace store persistence", () => {
  it("restore keeps the cached layout with its active panes and focus by ID", () => {
    const { workspace, editor, reader, terminal } = cachedLayout();
    expect(activeOf(workspace.layout.get())).toEqual([reader, terminal]);
    workspace.focus(editor);

    const { preferences } = devicePreferences({ workspace: { sidebarVisible: false } });
    const restored = new Workspace(() => true, preferences);
    restored.restore();
    expect(views(restored.layout.get())).toEqual([["editor", "reader"], ["terminal"]]);
    expect(activeOf(restored.layout.get())).toEqual([editor, terminal]);
    expect(restored.focused.get()).toBe(editor);
    expect(restored.sidebarVisible.get()).toBe(false);
    expect(findPane(restored.layout.get()!, reader)?.pane.props).toEqual({ path: "b.md" });
  });

  it("keeps focus and active panes out of the synced device layer", () => {
    const { preferences, set } = devicePreferences();
    const workspace = new Workspace(() => true, preferences);
    workspace.restore();
    set.mockClear();
    const editor = workspace.open("editor", { path: "a.ts" });
    const reader = workspace.open("reader", { path: "b.md" }, { side: "right" });
    workspace.focus(editor);
    workspace.cycleTab(1);
    workspace.close(reader);
    expect(set).not.toHaveBeenCalled();

    workspace.toggleSidebar();
    expect(set.mock.calls.at(-1)![2]).toEqual({ sidebarVisible: false });
  });

  it("keeps the splits as they were around a screen", () => {
    const { workspace, editor, reader, terminal } = cachedLayout();
    const before = activeOf(workspace.layout.get());
    // A screen never makes a split of its own.
    workspace.open("board", {}, { side: "down" });
    expect(groups(workspace.layout.get()!)).toHaveLength(2);
    workspace.focus(terminal);
    expect(activeOf(workspace.layout.get())).toEqual(before);
    expect([editor, reader, terminal].every((id) => findPane(workspace.layout.get()!, id))).toBe(true);
  });

  it("does not split a screen into a second copy of itself", () => {
    const workspace = new Workspace(() => true);
    expect(workspace.canSplit()).toBe(false);
    workspace.open("terminal", { session: "a" });
    workspace.open("board");
    expect(workspace.canSplit()).toBe(false);
    workspace.splitFocused("right");
    const panes = () => groups(workspace.layout.get()!).flatMap((group) => group.panes.map(({ view }) => view));
    expect(panes()).toEqual(["terminal", "board"]);
    workspace.close();
    workspace.splitFocused("right");
    expect(panes()).toEqual(["terminal", "terminal"]);
  });

  it("shows the agent list over a narrow screen and as the sidebar on a wide one", () => {
    const workspace = new Workspace(() => true);
    workspace.toggleSidebar();
    try {
      narrowScreen.set(true);
      workspace.focusTree();
      expect([workspace.agentsOpen.get(), workspace.sidebarVisible.get()]).toEqual([true, false]);
      workspace.agentsOpen.set(false);
      narrowScreen.set(false);
      workspace.focusTree();
      expect([workspace.agentsOpen.get(), workspace.sidebarVisible.get()]).toEqual([false, true]);
    } finally {
      narrowScreen.set(false);
    }
  });

  it("keeps the file open in Code when a file of another group closes", () => {
    const workspace = new Workspace(() => true);
    const terminal = workspace.open("terminal", { session: "a" });
    const kept = workspace.open("code", { path: "kept" }, { side: "right" });
    const closing = workspace.open("code", { path: "closing" });
    workspace.focus(terminal);
    const file = workspace.open("code", { path: "shown", place: "code" });
    workspace.close(closing);
    expect(workspace.focused.get()).toBe(file);
    expect(activeOf(workspace.layout.get())).toEqual([file, kept]);
    // Leaving Code still puts its group back.
    workspace.focus(kept);
    expect(activeOf(workspace.layout.get())).toEqual([terminal, kept]);
  });

  it("shows a session where it is already open, else over the last terminal", () => {
    const { workspace, terminal } = cachedLayout();
    workspace.open("board");
    workspace.show("terminal", { session: "other" });
    expect(workspace.focused.get()).toBe(terminal);
    expect(workspace.focusedPane()?.props).toEqual({ session: "other" });
    workspace.open("board");
    workspace.show("terminal", { session: "other" });
    expect(workspace.focused.get()).toBe(terminal);
  });

  it("open with reuseBy activates the existing pane instead of adding one", () => {
    const workspace = new Workspace(() => true);
    workspace.restore();
    const first = workspace.open("reader", { path: "a.md", line: "1" }, { reuseBy: ["path"] });
    workspace.open("editor", { path: "b.ts" });
    const again = workspace.open("reader", { path: "a.md", line: "9" }, { reuseBy: ["path"] });
    expect(again).toBe(first);
    expect(views(workspace.layout.get())).toEqual([["reader", "editor"]]);
    expect(activeOf(workspace.layout.get())).toEqual([first]);
    expect(workspace.focused.get()).toBe(first);
    expect(findPane(workspace.layout.get()!, first)?.pane.props.line).toBe("9");
    expect(workspace.open("reader", { path: "c.md" }, { reuseBy: ["path"] })).not.toBe(first);
  });

  it("a persisted pane with an unknown view is dropped on restore", () => {
    const { reader, terminal } = cachedLayout();
    const restored = new Workspace((view) => view !== "editor");
    restored.restore();
    expect(views(restored.layout.get())).toEqual([["reader"], ["terminal"]]);
    expect(activeOf(restored.layout.get())).toEqual([reader, terminal]);
  });
});
