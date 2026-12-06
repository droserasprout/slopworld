import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { watchLayoutRedraw } from "../src/app/layoutRedraw";
import { fakeApp } from "./fake-app";

/** Animation frames run only when the test says so. */
class Frames {
  #id = 0;
  readonly pending = new Map<number, () => void>();
  request = (callback: () => void) => {
    this.pending.set(++this.#id, callback);
    return this.#id;
  };
  cancel = (id: number) => this.pending.delete(id);
  next(): void {
    const due = [...this.pending.values()];
    this.pending.clear();
    for (const callback of due) callback();
  }
}

describe("layout redraw (Sidebar.LayoutChanged)", () => {
  let frames: Frames;
  beforeEach(() => {
    frames = new Frames();
    vi.stubGlobal("requestAnimationFrame", frames.request);
    vi.stubGlobal("cancelAnimationFrame", frames.cancel);
  });
  afterEach(() => vi.unstubAllGlobals());

  async function setup() {
    const fake = fakeApp();
    await fake.connect();
    const redraw = vi.spyOn(fake.hub, "redraw");
    const stop = watchLayoutRedraw(fake.app);
    const device = (layer: Record<string, unknown>) =>
      fake.preferences.set({ shared: {}, device: { ...fake.preferences.get().device, ...layer } });
    return { ...fake, redraw, stop, device };
  }

  it("repeated layout changes within two frames send one redraw; dispose cancels the frame", async () => {
    const { workspace, redraw, stop, device } = await setup();
    device({ sidebarWidth: 300 });
    workspace.sidebarVisible.set(false);
    frames.next();
    device({ sidebarSide: "right" });
    expect(redraw).not.toHaveBeenCalled();
    frames.next();
    expect(redraw).toHaveBeenCalledTimes(1);
    expect(frames.pending.size).toBe(0);

    device({ uiDensity: "compact" });
    stop();
    frames.next();
    frames.next();
    expect(redraw).toHaveBeenCalledTimes(1);
    // Disposed: later changes schedule nothing.
    device({ sidebarWidth: 320 });
    expect(frames.pending.size).toBe(0);
  });

  it("ignores preference changes that do not move the layout", async () => {
    const { redraw, device } = await setup();
    device({ uiFont: "Example Mono" });
    device({ sidebarWidth: undefined });
    frames.next();
    frames.next();
    expect(redraw).not.toHaveBeenCalled();
  });
});
