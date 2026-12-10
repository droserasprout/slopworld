import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ManualVisibility, type PageVisibility } from "../src/platform/pageVisibility";
import { fakeApp } from "./fake-app";

describe("FileWatches", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  const settle = () => vi.advanceTimersByTimeAsync(0);

  async function setup(page?: PageVisibility) {
    const fake = fakeApp(page);
    await fake.connect();
    const requests = () => fake.transport.sent.filter((payload) => payload.case === "watch").length;
    return { ...fake, watches: fake.app.services.files.watches, requests };
  }

  it("asks for everything held in one request and tells each holder", async () => {
    const { watches, watchRequest, requests, filesChanged } = await setup();
    const folder = vi.fn();
    const file = vi.fn();
    const other = vi.fn();
    watches.watch("directory", "/a", folder);
    watches.watch("file", "/a/x", file);
    watches.watch("file", "/a/x", other);
    await settle();
    expect(requests()).toBe(1);
    expect(watchRequest()).toEqual({ directories: ["/a"], files: ["/a/x"], checkouts: [] });
    expect(watches.watched("directory", "/a")).toBe(false);
    filesChanged({ armed: ["/a", "/a/x"], changed: ["/a/x"] });
    expect(watches.watched("directory", "/a")).toBe(true);
    expect(folder.mock.calls).toEqual([["armed"]]);
    expect(file.mock.calls).toEqual([["changed"]]);
    expect(other.mock.calls).toEqual([["changed"]]);
    filesChanged({ lost: ["/a"] });
    expect(watches.watched("directory", "/a")).toBe(false);
    expect(folder).toHaveBeenLastCalledWith("lost");
  });

  it("drops a path with its last holder, and needs it confirmed again after", async () => {
    const { watches, watchRequest, filesChanged } = await setup();
    const first = watches.watch("directory", "/a", () => {});
    const second = watches.watch("directory", "/a", () => {});
    await settle();
    filesChanged({ armed: ["/a"] });
    first();
    first();
    await settle();
    expect(watchRequest()?.directories).toEqual(["/a"]);
    second();
    await settle();
    expect(watchRequest()).toEqual({ directories: [], files: [], checkouts: [] });
    watches.watch("directory", "/a", () => {});
    await settle();
    expect(watches.watched("directory", "/a")).toBe(false);
  });

  it("keeps a path watched when it is released and taken again at once", async () => {
    const { watches, requests, filesChanged } = await setup();
    const release = watches.watch("directory", "/a", () => {});
    await settle();
    filesChanged({ armed: ["/a"] });
    release();
    watches.watch("directory", "/a", () => {});
    await settle();
    expect(watches.watched("directory", "/a")).toBe(true);
    expect(requests()).toBe(2);
  });

  it("asks again on a new connection and every minute, and says nothing without holders", async () => {
    const { watches, requests, reconnect, filesChanged } = await setup();
    await vi.advanceTimersByTimeAsync(120_000);
    expect(requests()).toBe(0);
    const release = watches.watch("directory", "/a", () => {});
    await settle();
    filesChanged({ armed: ["/a"] });
    await reconnect();
    await settle();
    expect(watches.watched("directory", "/a")).toBe(false);
    expect(requests()).toBe(2);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(requests()).toBe(3);
    release();
    await vi.advanceTimersByTimeAsync(180_000);
    expect(requests()).toBe(4);
  });

  it("watches nothing while the page is hidden", async () => {
    const page = new ManualVisibility();
    const { watches, watchRequest, filesChanged } = await setup(page);
    watches.watch("directory", "/a", () => {});
    await settle();
    filesChanged({ armed: ["/a"] });
    page.set(true);
    expect(watchRequest()).toEqual({ directories: [], files: [], checkouts: [] });
    expect(watches.watched("directory", "/a")).toBe(false);
    page.set(false);
    expect(watchRequest()?.directories).toEqual(["/a"]);
    expect(watches.watched("directory", "/a")).toBe(false);
    filesChanged({ armed: ["/a"] });
    expect(watches.watched("directory", "/a")).toBe(true);
  });

  it("confirms a folder and the checkout rooted at it apart", async () => {
    const { watches, watchRequest, filesChanged } = await setup();
    const folder = vi.fn();
    const checkout = vi.fn();
    watches.watch("directory", "/a", folder);
    watches.watch("checkout", "/a", checkout);
    await settle();
    expect(watchRequest()).toEqual({ directories: ["/a"], files: [], checkouts: ["/a"] });
    filesChanged({ armedCheckouts: ["/a"] });
    expect(watches.watched("checkout", "/a")).toBe(true);
    expect(watches.watched("directory", "/a")).toBe(false);
    expect(checkout).toHaveBeenCalledWith("armed");
    expect(folder).not.toHaveBeenCalled();
    filesChanged({ armed: ["/a"], changedCheckouts: ["/a"], lostCheckouts: ["/a"] });
    expect(watches.watched("checkout", "/a")).toBe(false);
    expect(watches.watched("directory", "/a")).toBe(true);
    expect(checkout).toHaveBeenLastCalledWith("lost");
  });

  it("switched off, asks for nothing and hears nothing until switched on", async () => {
    const { watches, watchRequest, filesChanged } = await setup();
    const listener = vi.fn();
    watches.watch("directory", "/a", listener);
    await settle();
    filesChanged({ armed: ["/a"] });
    watches.setEnabled(false);
    expect(watchRequest()).toEqual({ directories: [], files: [], checkouts: [] });
    expect(watches.watched("directory", "/a")).toBe(false);
    filesChanged({ armed: ["/a"] });
    expect(watches.watched("directory", "/a")).toBe(false);
    expect(listener).toHaveBeenCalledTimes(1);
    watches.setEnabled(true);
    expect(watchRequest()?.directories).toEqual(["/a"]);
  });
});
