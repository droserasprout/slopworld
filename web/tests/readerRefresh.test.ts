import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { readerRevisions, watchReaderFiles } from "../src/views/readers/readerRefresh";
import { findPane } from "../src/workspace/layout";
import { fakeApp } from "./fake-app";
import { deferred } from "./support";

const sweep = () => vi.advanceTimersByTimeAsync(5000);

describe("reader file refresh (watchReaderFiles)", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  async function setup() {
    const fake = fakeApp();
    await fake.connect();
    const stop = watchReaderFiles(fake.app);
    return { ...fake, stop };
  }

  const open = (workspace: ReturnType<typeof fakeApp>["workspace"], path: string) =>
    workspace.open("reader", { scope: "k", path });

  it("reloads a native reader in place when its file's stamp changes", async () => {
    const { workspace, stat, stop } = await setup();
    const pane = open(workspace, "a.md");
    await sweep();
    const before = readerRevisions.get().get(pane) ?? 0;
    stat.mockResolvedValue({ isFile: true, stamp: "2" });
    await sweep();
    expect(readerRevisions.get().get(pane)).toBe(before + 1);
    stop();
  });

  it("reloads every reader of a changed file", async () => {
    const { workspace, stat, stop } = await setup();
    const panes = [open(workspace, "a.md"), open(workspace, "a.md")];
    await sweep();
    stat.mockResolvedValue({ isFile: true, stamp: "2" });
    await sweep();
    expect(panes.map((id) => readerRevisions.get().get(id))).toEqual([1, 1]);
    stop();
  });

  it("a stat that resolves after the pane changed identity is ignored", async () => {
    const { workspace, stat, stop } = await setup();
    const pane = open(workspace, "a.md");
    const probe = deferred<{ isFile: boolean; stamp: string }>();
    stat.mockReturnValueOnce(probe.promise);
    await sweep();
    workspace.replace(pane, "reader", { scope: "k", path: "b.md" });
    probe.resolve({ isFile: false, stamp: "" });
    await vi.advanceTimersByTimeAsync(0);
    expect(findPane(workspace.layout.get()!, pane)?.pane.props.path).toBe("b.md");
    stop();
  });

  it("a stat from a replaced connection is ignored", async () => {
    const fake = await setup();
    const pane = open(fake.workspace, "a.md");
    const probe = deferred<{ isFile: boolean; stamp: string }>();
    fake.stat.mockReturnValueOnce(probe.promise);
    await sweep();
    await fake.reconnect();
    probe.resolve({ isFile: false, stamp: "" });
    await vi.advanceTimersByTimeAsync(0);
    expect(findPane(fake.workspace.layout.get()!, pane)).not.toBeNull();
    fake.stop();
  });

  it("tells code views and editors of a changed stamp but leaves diffs alone", async () => {
    const { workspace, stat, stop } = await setup();
    const view = workspace.open("code", { scope: "k", path: "a.ts", intent: "view" });
    const edit = workspace.open("code", { scope: "k", path: "b.ts", intent: "edit" });
    const diff = workspace.open("code", { scope: "k", path: "c.ts", intent: "diff" });
    await sweep();
    stat.mockResolvedValue({ isFile: true, stamp: "2" });
    await sweep();
    expect(readerRevisions.get().get(view)).toBe(1);
    // Once for the first check, which has the editor compare, and once for the change.
    expect(readerRevisions.get().get(edit)).toBe(2);
    expect(readerRevisions.get().has(diff)).toBe(false);
    expect(stat.mock.calls.map(([target]) => target.path)).not.toContain("c.ts");
    stop();
  });

  it("keeps an editor whose file is gone, telling it once and again when the file returns", async () => {
    const { workspace, stat, stop } = await setup();
    const edit = workspace.open("code", { scope: "k", path: "b.ts", intent: "edit" });
    await sweep();
    stat.mockResolvedValue({ isFile: false, stamp: "" });
    await sweep();
    await sweep();
    expect(findPane(workspace.layout.get()!, edit)).not.toBeNull();
    expect(readerRevisions.get().get(edit)).toBe(2);
    stat.mockResolvedValue({ isFile: true, stamp: "1" });
    await sweep();
    expect(readerRevisions.get().get(edit)).toBe(3);
    stop();
  });

  it("a missing file closes only its pane", async () => {
    const { workspace, stat, stop } = await setup();
    const gone = open(workspace, "gone.md");
    const kept = open(workspace, "kept.md");
    stat.mockImplementation(async (target) =>
      target.path === "gone.md" ? { isFile: false, stamp: "" } : { isFile: true, stamp: "1" },
    );
    await sweep();
    expect(findPane(workspace.layout.get()!, gone)).toBeNull();
    expect(findPane(workspace.layout.get()!, kept)).not.toBeNull();
    stop();
  });

  it("checks nothing while disconnected and stops checking once disposed", async () => {
    const fake = await setup();
    open(fake.workspace, "a.md");
    fake.transport.handlers!.closed("gone");
    await sweep();
    expect(fake.stat).not.toHaveBeenCalled();
    await fake.reconnect();
    await sweep();
    expect(fake.stat).toHaveBeenCalledTimes(1);
    fake.stop();
    await sweep();
    expect(fake.stat).toHaveBeenCalledTimes(1);
  });

  describe("with the daemon watching", () => {
    async function watched() {
      const fake = await setup();
      const pane = open(fake.workspace, "a.md");
      await sweep();
      expect(fake.watchRequest()).toEqual({ directories: [], files: ["/repo/a.md"], checkouts: [] });
      fake.filesChanged({ armed: ["/repo/a.md"] });
      await vi.advanceTimersByTimeAsync(0);
      fake.stat.mockClear();
      return { ...fake, pane };
    }

    it("checks a file when it changes and otherwise once a minute", async () => {
      const { filesChanged, stat, stop, pane } = await watched();
      await vi.advanceTimersByTimeAsync(50_000);
      expect(stat).not.toHaveBeenCalled();
      const before = readerRevisions.get().get(pane) ?? 0;
      stat.mockResolvedValue({ isFile: true, stamp: "2" });
      filesChanged({ changed: ["/repo/a.md"] });
      await vi.advanceTimersByTimeAsync(0);
      expect(stat).toHaveBeenCalledTimes(1);
      expect(readerRevisions.get().get(pane)).toBe(before + 1);
      await vi.advanceTimersByTimeAsync(65_000);
      expect(stat).toHaveBeenCalledTimes(2);
      stop();
    });

    it("checks again when the file changes during a check", async () => {
      const { filesChanged, stat, stop } = await watched();
      const probe = deferred<{ isFile: boolean; stamp: string }>();
      stat.mockReturnValueOnce(probe.promise);
      filesChanged({ changed: ["/repo/a.md"] });
      filesChanged({ changed: ["/repo/a.md"] });
      expect(stat).toHaveBeenCalledTimes(1);
      probe.resolve({ isFile: true, stamp: "1" });
      await vi.advanceTimersByTimeAsync(0);
      expect(stat).toHaveBeenCalledTimes(2);
      stop();
    });

    it("polls again once the watch is lost or the connection is replaced", async () => {
      const { filesChanged, reconnect, stat, stop } = await watched();
      filesChanged({ lost: ["/repo/a.md"] });
      await sweep();
      await sweep();
      expect(stat).toHaveBeenCalledTimes(3);
      filesChanged({ armed: ["/repo/a.md"] });
      await reconnect();
      stat.mockClear();
      await sweep();
      await sweep();
      expect(stat).toHaveBeenCalledTimes(2);
      stop();
    });

    it("stops watching a closed reader's file", async () => {
      const { workspace, watchRequest, stop, pane } = await watched();
      workspace.close(pane);
      await sweep();
      expect(watchRequest()).toEqual({ directories: [], files: [], checkouts: [] });
      stop();
    });
  });
});
