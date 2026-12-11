import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { watchBundleUpdates } from "../src/app/bundleUpdates";
import type { AppContext } from "../src/app/context";
import type { ProjectsService } from "../src/app/services/projects";
import { Value } from "../src/hub/value";
import { setTerminalFont, terminalFontPreference } from "../src/platform/fonts";
import { openProjectFilter } from "../src/sidebar/projectFilter";
import type { MenuItem } from "../src/ui/kit/overlay";
import { bindPreferences } from "../src/views/settings/bindings";
import { CursorBlink, FrameTask } from "../src/views/terminal/scheduling";

const overlay = vi.hoisted(() => ({ openMenuUnder: vi.fn() }));
vi.mock("../src/ui/kit/overlay", async (original) => ({ ...(await original<object>()), ...overlay }));

beforeEach(() => void vi.useFakeTimers());
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("terminal frame work", () => {
  it("shares one frame between requests and runs nothing once cancelled", () => {
    const frames = new Map<number, () => void>();
    let id = 0;
    vi.stubGlobal("requestAnimationFrame", (run: () => void) => (frames.set(++id, run), id));
    vi.stubGlobal("cancelAnimationFrame", (frame: number) => frames.delete(frame));
    const paint = () => {
      for (const [frame, run] of [...frames]) {
        frames.delete(frame);
        run();
      }
    };
    const run = vi.fn();
    const task = new FrameTask(run);
    task.request();
    task.request();
    paint();
    expect(run).toHaveBeenCalledTimes(1);
    task.request();
    task.cancel();
    paint();
    expect(run).toHaveBeenCalledTimes(1);
    task.request();
    paint();
    expect(run).toHaveBeenCalledTimes(2);
  });

  it("blinks every half second while painted, and shows the cursor after input", () => {
    vi.stubGlobal("window", globalThis);
    const repaint = vi.fn();
    const blink = new CursorBlink(repaint);
    blink.arm();
    blink.arm();
    vi.advanceTimersByTime(500);
    expect(blink.on).toBe(false);
    expect(repaint).toHaveBeenCalledTimes(1);
    vi.advanceTimersByTime(5000);
    expect(repaint).toHaveBeenCalledTimes(1);
    blink.arm();
    blink.restart();
    expect(blink.on).toBe(true);
    vi.advanceTimersByTime(5000);
    expect(blink.on).toBe(true);
  });
});

describe("project filter menu", () => {
  it("lists projects by name and reads its ticks afresh", () => {
    const filter = new Value<readonly string[] | null>(null);
    const projects = {
      projectFilter: filter,
      catalog: {
        value: new Value([
          { project: { id: "2", name: "zeta" } },
          { project: { id: "1", name: "alpha" }, error: "gone" },
          { project: { id: "3" } },
        ]),
      },
      passes: (id: string) => filter.get()?.includes(id) ?? true,
      setProjectFilter: vi.fn((ids: readonly string[] | null) => filter.set(ids)),
      toggleProject: vi.fn(),
    };
    openProjectFilter(projects as unknown as ProjectsService, {} as Element);
    const items = overlay.openMenuUnder.mock.lastCall![1] as () => MenuItem[];
    const ticks = () => items().map(({ label, checked }) => [label, checked]);
    expect(ticks()).toEqual([
      ["All projects", true],
      ["alpha (unavailable)", true],
      ["zeta", true],
      ["No project", true],
    ]);
    items()[0]!.run!();
    expect(ticks().map(([, checked]) => checked)).toEqual([false, false, false, false]);
    filter.set(["2"]);
    expect(ticks().map(([, checked]) => checked)).toEqual([false, false, true, false]);
    items()[0]!.run!();
    expect(filter.get()).toBeNull();
    items()[1]!.run!();
    expect(projects.toggleProject).toHaveBeenLastCalledWith("1");
    items()[3]!.run!();
    expect(projects.toggleProject).toHaveBeenLastCalledWith("");
  });
});

describe("applying preferences", () => {
  function bind(device: Record<string, unknown> = {}, shared: Record<string, unknown> = {}) {
    const layers = new Value({ device, shared });
    const set = vi.fn((_: string, key: string, value: unknown) =>
      layers.set({ ...layers.get(), device: { ...layers.get().device, [key]: value } }),
    );
    const listingOptions = new Value({ hidden: false, ignored: false });
    const setEnabled = vi.fn();
    const setOverrides = vi.fn();
    bindPreferences({
      services: { preferences: { layers, set }, files: { listingOptions, watches: { setEnabled } } },
      commands: { setOverrides },
    } as unknown as AppContext);
    return { layers, set, listingOptions, setEnabled, setOverrides };
  }

  it("takes well-formed key bindings, once per change", () => {
    const keybindings = { a: ["F2"], b: [], broken: "F3", mixed: ["F4", 5] };
    const { layers, setOverrides } = bind({}, { keybindings });
    expect(setOverrides.mock.calls).toEqual([[{ a: ["F2"], b: [] }]]);
    layers.set({ ...layers.get(), device: { uiScale: 1 } });
    expect(setOverrides).toHaveBeenCalledTimes(1);
    layers.set({ ...layers.get(), shared: {} });
    expect(setOverrides).toHaveBeenLastCalledWith({});
  });

  it("follows file preferences, without publishing unchanged listing options", () => {
    const { layers, listingOptions, setEnabled } = bind();
    const changed = vi.fn();
    listingOptions.subscribe(changed);
    layers.set({ ...layers.get(), device: { uiScale: 1 } });
    expect(changed).not.toHaveBeenCalled();
    layers.set({ ...layers.get(), device: { sidebarIgnoredFiles: true, watchFiles: false } });
    expect(listingOptions.get()).toEqual({ hidden: false, ignored: true });
    expect(setEnabled).toHaveBeenLastCalledWith(false);
  });

  it("applies a saved terminal font without saving it back, and saves a chosen one", () => {
    const { layers, set } = bind();
    layers.set({ ...layers.get(), device: { terminalFont: "Saved Mono", terminalSize: 17 } });
    expect(terminalFontPreference.get()).toMatchObject({ family: "Saved Mono", size: 17 });
    expect(set).not.toHaveBeenCalled();
    setTerminalFont({ family: "Chosen Mono", size: 18 });
    expect(layers.get().device).toMatchObject({ terminalFont: "Chosen Mono", terminalSize: 18 });
  });
});

describe("client updates", () => {
  const page = (hash: string) => `<script type="module" src="/assets/index-${hash}.js"></script>`;

  function watch(entry: string | undefined) {
    const listeners = new Map<string, () => void>();
    const doc = {
      hidden: false,
      querySelectorAll: () => (entry ? [{ src: `https://host/assets/index-${entry}.js` }] : []),
      addEventListener: (name: string, run: () => void) => listeners.set(name, run),
      removeEventListener: (name: string) => listeners.delete(name),
    };
    vi.stubGlobal("document", doc);
    vi.stubGlobal("location", { href: "https://host/" });
    const fetched = vi.fn(async (): Promise<unknown> => ({ ok: true, text: async () => page("old") }));
    vi.stubGlobal("fetch", fetched);
    const offer = vi.fn();
    return { doc, fetched, offer, listeners, stop: watchBundleUpdates(offer) };
  }
  const tick = () => vi.advanceTimersByTimeAsync(10_000);

  it("offers a newer build once", async () => {
    const { fetched, offer } = watch("old");
    await tick();
    expect(offer).not.toHaveBeenCalled();
    fetched.mockResolvedValue({ ok: true, text: async () => page("new") });
    await tick();
    await tick();
    expect(offer).toHaveBeenCalledTimes(1);
    expect(fetched).toHaveBeenCalledTimes(2);
  });

  it("rides out failures and pages without an entry", async () => {
    const { fetched, offer } = watch("old");
    fetched.mockRejectedValueOnce(new Error("offline"));
    await tick();
    fetched.mockResolvedValueOnce({ ok: false, text: async () => page("new") });
    await tick();
    fetched.mockResolvedValueOnce({ ok: true, text: async () => "building" });
    await tick();
    expect(offer).not.toHaveBeenCalled();
    expect(fetched).toHaveBeenCalledTimes(3);
  });

  it("waits while hidden, checks on return and stops", async () => {
    const { doc, fetched, listeners, stop } = watch("old");
    doc.hidden = true;
    await tick();
    expect(fetched).not.toHaveBeenCalled();
    doc.hidden = false;
    listeners.get("visibilitychange")!();
    expect(fetched).toHaveBeenCalledTimes(1);
    stop();
    await tick();
    expect(fetched).toHaveBeenCalledTimes(1);
    expect(listeners.size).toBe(0);
  });

  it("does nothing without a hashed entry, as on the dev server", async () => {
    const { fetched } = watch(undefined);
    await tick();
    expect(fetched).not.toHaveBeenCalled();
  });
});
