import { afterEach, describe, expect, it, vi } from "vitest";
import type { AppContext } from "../src/app/context";
import { Value } from "../src/hub/value";
import { bindWindow } from "../src/platform/window";

describe("browser page exit", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("releases browser radio on pagehide, which no status widget owns", () => {
    const page = new EventTarget();
    vi.stubGlobal("window", page);
    vi.stubGlobal("document", Object.assign(new EventTarget(), { fullscreenElement: null }));
    const closeLocal = vi.fn();
    const app = {
      hub: { transport: { kind: "browser" }, generation: 1, connected: false, sessions: new Value([]) },
      services: {
        preferences: { layers: new Value({ shared: {}, device: { radioStopOnExit: false } }) },
        jukebox: { closeLocal, stopForExit: () => Promise.resolve() },
      },
    } as unknown as AppContext;
    bindWindow(app);
    expect(closeLocal).not.toHaveBeenCalled();
    page.dispatchEvent(Object.assign(new Event("pagehide"), { persisted: true }));
    expect(closeLocal).toHaveBeenCalledTimes(1);
  });
});
