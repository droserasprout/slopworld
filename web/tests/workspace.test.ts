import { afterEach, describe, expect, it, vi } from "vitest";
import type { PreferencesService } from "../src/app/services/preferences";
import { Value } from "../src/hub/value";
import { findPane, groups, type LayoutNode } from "../src/workspace/layout";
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

  it("restores the cached layout with the device overlay's focus and falls back on an unknown pane", () => {
    vi.stubGlobal("localStorage", memoryStorage());
    const first = new Workspace(() => true);
    const a = first.open("t", { n: "a" });
    const b = first.open("t", { n: "b" }, { side: "right" });
    first.focus(a);

    // The device overlay wins over the browser cache.
    const synced = new Workspace(() => true, preferences({ workspace: { focused: b, active: {} } }));
    synced.restore();
    expect(synced.focused.get()).toBe(b);
    expect(groups(synced.layout.get()!).map((g) => g.panes[0]!.props.n)).toEqual(["a", "b"]);

    const stale = new Workspace(() => true, preferences({ workspace: { focused: "gone", active: {} } }));
    stale.restore();
    expect(stale.focused.get()).toBe(a);

    // A remote overlay change moves focus without touching the panes.
    const remote = preferences({ workspace: { focused: a, active: {} } });
    const live = new Workspace(() => true, remote);
    live.restore();
    remote.layers.set({ shared: {}, device: { workspace: { focused: b, active: {} } } });
    expect(live.focused.get()).toBe(b);
    expect(findPane(live.layout.get()!, a)).not.toBeNull();
  });
});

/** The device layer of daemon preferences, as the workspace reads and writes it. */
function devicePreferences(device: Record<string, unknown> = {}) {
  const layers = new Value({ shared: {}, device });
  const set = vi.fn((_scope: string, key: string, value: unknown) => {
    layers.set({ shared: {}, device: { ...layers.get().device, [key]: value } });
  });
  return { preferences: { layers, set } as unknown as PreferencesService, set };
}

const views = (layout: LayoutNode | null) => (layout ? groups(layout).map((g) => g.panes.map((p) => p.view)) : []);
const activeOf = (layout: LayoutNode | null) => (layout ? groups(layout).map((g) => g.active) : []);

/** A cached layout of two groups: [editor, reader] beside [terminal]. */
function cachedLayout() {
  const workspace = new Workspace(() => true);
  workspace.restore();
  const editor = workspace.open("editor", { path: "a.ts" });
  const reader = workspace.open("reader", { path: "b.md" });
  const terminal = workspace.open("terminal", { session: "agent" }, { side: "right" });
  return { workspace, editor, reader, terminal };
}

describe("workspace store persistence", () => {
  it("restore keeps the cached layout and applies the device overlay's active pane by ID", () => {
    const { workspace, editor, reader, terminal } = cachedLayout();
    const saved = workspace.layout.get()!;
    expect(activeOf(saved)).toEqual([reader, terminal]);
    const [left] = groups(saved);

    // Another device picked the editor tab and focused it; the cache is this browser's.
    const { preferences } = devicePreferences({
      workspace: { active: { [left!.id]: editor }, focused: editor, sidebarTab: "git" },
    });
    const restored = new Workspace(() => true, preferences);
    restored.restore();
    expect(views(restored.layout.get())).toEqual([["editor", "reader"], ["terminal"]]);
    expect(activeOf(restored.layout.get())).toEqual([editor, terminal]);
    expect(restored.focused.get()).toBe(editor);
    expect(restored.sidebarTab.get()).toBe("git");
    // Identity survives: the same pane IDs, not positions or labels.
    expect(findPane(restored.layout.get()!, reader)?.pane.props).toEqual({ path: "b.md" });
  });

  it("persists the overlay by pane ID to the device layer", () => {
    const { preferences, set } = devicePreferences();
    const workspace = new Workspace(() => true, preferences);
    workspace.restore();
    const editor = workspace.open("editor", { path: "a.ts" });
    workspace.open("reader", { path: "b.md" });
    workspace.focus(editor);
    const overlay = set.mock.calls.at(-1)![2] as { focused: string; active: Record<string, string> };
    expect(overlay.focused).toBe(editor);
    expect(Object.values(overlay.active)).toEqual([editor]);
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
    // Another path is another pane.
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
