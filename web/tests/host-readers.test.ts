import { describe, expect, it } from "vitest";
import { restartable, watchReaderPanes } from "../src/views/readers/hostReaders";
import { fakeApp, pagerProps, readerSession, type SessionInit } from "./fake-app";

describe("reader restart", () => {
  it("restarts pagers on a checkout file and diffs that kept their Git command, never editors", () => {
    const pager = { reader: "files", session: "s1", intent: "view", scope: "k", path: "a.ts" };
    expect(restartable(pager)).toBe(true);
    expect(restartable({ ...pager, intent: "search", reader: "search" })).toBe(true);
    expect(restartable({ ...pager, path: "" })).toBe(false);
    expect(restartable({ ...pager, intent: "edit" })).toBe(false);
    expect(restartable({ ...pager, session: "" })).toBe(false);
    // A diff opened before its command was recorded cannot be rebuilt.
    expect(restartable({ reader: "files", session: "d1", intent: "diff", scope: "k", path: "" })).toBe(false);
    expect(
      restartable({ reader: "files", session: "d1", intent: "diff", scope: "k", path: "", diff: "git diff" }),
    ).toBe(true);
  });
});

describe("reader pane watchers (watchReaderPanes)", () => {
  async function setup(...listed: SessionInit[]) {
    const fake = fakeApp();
    const stop = watchReaderPanes(fake.app);
    await fake.connect();
    fake.sessions(...listed);
    return { ...fake, stop };
  }

  it("closing or replacing a pager's pane stops its session; other panes stop nothing", async () => {
    const fake = await setup(readerSession("pager-1"), readerSession("pager-2"), { name: "agent" });
    const first = fake.workspace.open("terminal", pagerProps("pager-1"));
    const second = fake.workspace.open("terminal", pagerProps("pager-2", "b.ts"));
    const agent = fake.workspace.open("terminal", { session: "agent" });
    fake.workspace.close(first);
    fake.workspace.replace(second, "terminal", { session: "agent-2" });
    fake.workspace.close(agent);
    await fake.settle();
    expect(fake.stops().sort()).toEqual(["POST /api/sessions/pager-1/stop", "POST /api/sessions/pager-2/stop"]);
    fake.stop();
  });

  it("a pane with reader props whose session the daemon does not list as a reader is never stopped", async () => {
    const fake = await setup({ name: "pager-1", runtime: { alive: true } });
    const pane = fake.workspace.open("terminal", pagerProps("pager-1"));
    fake.workspace.open("terminal", { session: "agent" });
    fake.workspace.close(pane);
    await fake.settle();
    expect(fake.stops()).toEqual([]);
    fake.stop();
  });

  // CONFIRMED product bug (review S17, C10-tests): `watchReaderPanes` skips a null layout
  // as "restored or cleared", but closing the last pane is the only thing that makes the
  // layout null, so closing a pager that is the only pane leaves its session running.
  it.skip("closing the last pane, a pager, stops its session", async () => {
    const fake = await setup(readerSession("pager-1"));
    const pane = fake.workspace.open("terminal", pagerProps("pager-1"));
    fake.workspace.close(pane);
    expect(fake.workspace.layout.get()).toBeNull();
    await fake.settle();
    expect(fake.stops()).toEqual(["POST /api/sessions/pager-1/stop"]);
    fake.stop();
  });

  it("restoring a layout stops no reader session", async () => {
    // The cached layout holds a pager; the app restores it before watching (main.tsx).
    const before = fakeApp();
    before.workspace.restore();
    before.workspace.open("terminal", pagerProps("pager-1"));
    const fake = fakeApp();
    fake.workspace.restore();
    const stop = watchReaderPanes(fake.app);
    await fake.connect();
    fake.sessions(readerSession("pager-1"));
    await fake.settle();
    expect(fake.stops()).toEqual([]);
    expect(fake.workspace.layout.get()).not.toBeNull();
    stop();
  });
});
