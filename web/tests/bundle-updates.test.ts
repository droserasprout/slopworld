import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  claimReload,
  clientUpdate,
  isFailedImport,
  type StaleBundlePage,
  servedEntry,
  staleBundleRecovery,
} from "../src/app/bundleUpdates";

it("reads the hashed entry script from a served index.html", () => {
  const html =
    '<script type="module" crossorigin src="/assets/index-B-C_BF9m.js"></script><link href="/assets/index-x.css">';
  expect(servedEntry(html)).toBe("/assets/index-B-C_BF9m.js");
  expect(servedEntry('<script type="module" src="/src/main.tsx"></script>')).toBeUndefined();
});

it("recognizes each browser's failed module fetch and Vite's failed CSS preload", () => {
  for (const message of [
    "Failed to fetch dynamically imported module: http://daemon.test/assets/codeMirror-OLD.js",
    "error loading dynamically imported module: http://daemon.test/assets/index-OLD.js",
    "Importing a module script failed.",
    "Unable to preload CSS for /assets/reader-OLD.css",
  ])
    expect(isFailedImport(new TypeError(message))).toBe(true);
  expect(isFailedImport(new Error("No such file"))).toBe(false);
  expect(isFailedImport("Failed to fetch dynamically imported module")).toBe(false);
});

describe("the automatic reload's loop guard", () => {
  it("allows one reload, then none within five minutes, then one again", () => {
    expect(claimReload(sessionLike(), 0)).toBe(true);
    const storage = sessionLike();
    expect(claimReload(storage, 1_000_000)).toBe(true);
    expect(claimReload(storage, 1_000_000 + 4 * 60_000)).toBe(false);
    expect(claimReload(storage, 1_000_000 + 5 * 60_000)).toBe(true);
  });

  it("never reloads when the tab cannot remember a reload", () => {
    expect(claimReload(undefined, 1_000_000)).toBe(false);
    const blocked = {
      getItem: () => null,
      setItem: () => {
        throw new DOMException("quota", "QuotaExceededError");
      },
    };
    expect(claimReload(blocked, 1_000_000)).toBe(false);
  });
});

describe("a failed import on a page left open across an update", () => {
  const failed = new TypeError("Failed to fetch dynamically imported module: /assets/codeMirror-OLD.js");
  beforeEach(() => clientUpdate.set(false));

  function page(overrides: Partial<StaleBundlePage> = {}) {
    const reload = vi.fn();
    const served = vi.fn(async () => "/assets/index-NEW.js" as string | undefined);
    const storage = sessionLike();
    return {
      reload,
      served,
      storage,
      page: {
        running: "/assets/index-OLD.js",
        served,
        unsaved: () => false,
        reload,
        storage,
        now: () => 1_000_000,
        ...overrides,
      } satisfies StaleBundlePage,
    };
  }

  it("reloads once when the daemon serves a newer build and nothing is unsaved", async () => {
    const { page: stale, reload } = page();
    const recover = staleBundleRecovery(stale);
    await recover(failed);
    expect(clientUpdate.get()).toBe(true);
    expect(reload).toHaveBeenCalledOnce();
    await recover(failed);
    expect(reload).toHaveBeenCalledOnce();
  });

  it("does not reload again after an automatic reload brought back a broken build", async () => {
    const first = page();
    await staleBundleRecovery(first.page)(failed);
    // The reloaded page: same tab storage, a new recovery, and the chunk still missing.
    const reloaded = page({ storage: first.storage, now: () => 1_000_000 + 30_000 });
    await staleBundleRecovery(reloaded.page)(failed);
    expect(reloaded.reload).not.toHaveBeenCalled();
    expect(clientUpdate.get()).toBe(true);
  });

  it("keeps the page and only offers the reload while something is unsaved", async () => {
    const { page: stale, reload } = page({ unsaved: () => true });
    await staleBundleRecovery(stale)(failed);
    expect(clientUpdate.get()).toBe(true);
    expect(reload).not.toHaveBeenCalled();
  });

  it("leaves a failure the served build does not explain to the caller", async () => {
    const same = page({ served: async () => "/assets/index-OLD.js" });
    await staleBundleRecovery(same.page)(failed);
    const unreachable = page({
      served: async () => {
        throw new TypeError("Failed to fetch");
      },
    });
    await staleBundleRecovery(unreachable.page)(failed);
    expect(same.reload).not.toHaveBeenCalled();
    expect(unreachable.reload).not.toHaveBeenCalled();
    expect(clientUpdate.get()).toBe(false);
  });

  it("ignores other errors and pages without a hashed build", async () => {
    const other = page();
    await staleBundleRecovery(other.page)(new Error("No such file"));
    const dev = page({ running: undefined });
    await staleBundleRecovery(dev.page)(failed);
    expect(other.served).not.toHaveBeenCalled();
    expect(dev.served).not.toHaveBeenCalled();
    expect(clientUpdate.get()).toBe(false);
  });

  it("asks the daemon once while several imports fail together", async () => {
    let answer!: (entry: string) => void;
    const served = vi.fn(() => new Promise<string | undefined>((resolve) => (answer = resolve)));
    const { page: stale, reload } = page({ served });
    const recover = staleBundleRecovery(stale);
    const first = recover(failed);
    await recover(failed);
    answer("/assets/index-NEW.js");
    await first;
    expect(served).toHaveBeenCalledOnce();
    expect(reload).toHaveBeenCalledOnce();
  });
});

function sessionLike(): Pick<Storage, "getItem" | "setItem"> {
  const items = new Map<string, string>();
  return { getItem: (key) => items.get(key) ?? null, setItem: (key, value) => void items.set(key, value) };
}
