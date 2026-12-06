import { afterEach, describe, expect, it, vi } from "vitest";
import type { PreferencesService } from "../src/app/services/preferences";
import { Value } from "../src/hub/value";
import { findPane, groups } from "../src/workspace/layout";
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
