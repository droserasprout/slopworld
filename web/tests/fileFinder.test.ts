import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FileFinder, matchesFile } from "../src/app/services/fileFinder";
import type { BrowseScope } from "../src/app/services/projects";
import type { Hub } from "../src/hub/hub";
import { Value } from "../src/hub/value";

const checkout = (name: string, root = `/${name}`) => ({ key: name, label: name, root }) as BrowseScope;

interface Reply {
  path?: string;
  files: { path: string; score: number }[];
}
interface Request {
  path: string;
  q: string;
  hidden: boolean;
  signal: AbortSignal;
  reply(reply: Reply): void;
  fail(error: Error): void;
}

function setup(scopes: BrowseScope[], found: { findFiles: boolean } | null = { findFiles: true }) {
  const capabilities = new Value(found);
  const selected = new Value<readonly BrowseScope[]>(scopes);
  const requests: Request[] = [];
  const call = (
    _route: string,
    _method: string,
    { query, signal }: { query: { path: string; q: string; hidden: boolean }; signal: AbortSignal },
  ) =>
    new Promise((resolve, fail) => {
      requests.push({
        ...query,
        signal,
        reply: (reply) => resolve({ path: query.path, truncated: false, ...reply }),
        fail,
      });
    });
  const finder = new FileFinder(
    { call, capabilities } as unknown as Hub,
    {
      selected,
      acceptedGeneration: new Value(0),
      hasCurrentCatalog: () => selected.get().length > 0,
    } as unknown as ConstructorParameters<typeof FileFinder>[1],
    () => true,
  );
  const ask = async (query: string) => {
    finder.ask(query);
    await vi.advanceTimersByTimeAsync(150);
  };
  return {
    finder,
    capabilities,
    selected,
    requests,
    ask,
    found: () => finder.found.get().map(({ scope, path }) => `${scope.key}:${path}`),
  };
}

const flush = () => vi.advanceTimersByTimeAsync(0);

describe("finding files by name", () => {
  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => void vi.useRealTimers());

  it("asks every checkout once typing pauses and merges the answers by score", async () => {
    const { finder, requests, ask, found } = setup([checkout("main"), checkout("topic")]);
    finder.ask("a");
    finder.ask("ap");
    await ask("app");
    expect(requests.map(({ path, q, hidden }) => [path, q, hidden])).toEqual([
      ["/main", "app", true],
      ["/topic", "app", true],
    ]);
    expect(finder.busy.get()).toBe(true);
    // The same score keeps the catalog's order, whichever answers first.
    requests[1]!.reply({ files: [{ path: "app.ts", score: 9 }] });
    await flush();
    expect(found()).toEqual(["topic:app.ts"]);
    requests[0]!.reply({
      files: [
        { path: "app.ts", score: 9 },
        { path: "x/app.css", score: 5 },
      ],
    });
    await flush();
    expect(found()).toEqual(["main:app.ts", "topic:app.ts", "main:x/app.css"]);
    expect(finder.busy.get()).toBe(false);
  });

  it("aborts a superseded request and ignores its late answer", async () => {
    const { finder, requests, ask, found } = setup([checkout("main")]);
    await ask("old");
    await ask("new");
    expect(requests[0]!.signal.aborted).toBe(true);
    requests[1]!.reply({ files: [{ path: "new.ts", score: 1 }] });
    await flush();
    requests[0]!.reply({ files: [{ path: "old.ts", score: 1 }] });
    await flush();
    expect(found()).toEqual(["main:new.ts"]);

    finder.ask("");
    expect(found()).toEqual([]);
    await ask("newer");
    finder.stop();
    expect(requests[2]!.signal.aborted).toBe(true);
    expect(finder.busy.get()).toBe(false);
  });

  it("asks nothing of a daemon without the route, or for a single letter", async () => {
    for (const capabilities of [null, { findFiles: false }]) {
      const old = setup([checkout("main")], capabilities);
      await old.ask("app");
      expect(old.finder.supported()).toBe(false);
      expect(old.requests).toEqual([]);
      expect(old.finder.busy.get()).toBe(false);
    }
    const { requests, ask } = setup([checkout("main")]);
    await ask(" a ");
    expect(requests).toEqual([]);
  });

  it("looks for text typed before the checkouts or the daemon's abilities were known", async () => {
    const { finder, requests, ask, capabilities, selected } = setup([], null);
    const release = finder.retain();
    await ask("app");
    capabilities.set({ findFiles: true });
    selected.set([checkout("main")]);
    await vi.advanceTimersByTimeAsync(150);
    expect(requests.map(({ path, q }) => [path, q])).toEqual([["/main", "app"]]);

    // A lost connection drops the request; nothing follows once released.
    capabilities.set(null);
    expect(requests[0]!.signal.aborted).toBe(true);
    release();
    capabilities.set({ findFiles: true });
    await vi.advanceTimersByTimeAsync(150);
    expect(requests).toHaveLength(1);
  });

  it("keeps the other checkouts' files when one fails, and says which failed", async () => {
    const { finder, requests, ask, found } = setup([checkout("main"), checkout("gone"), checkout("moved")]);
    await ask("app");
    requests[0]!.reply({ files: [{ path: "app.ts", score: 1 }] });
    requests[1]!.fail(new Error("no such directory"));
    requests[2]!.reply({ path: "/elsewhere", files: [{ path: "app.ts", score: 1 }] });
    await flush();
    expect(found()).toEqual(["main:app.ts"]);
    expect(finder.errors.get()).toEqual([
      "gone: no such directory",
      "moved: The daemon searched a different directory.",
    ]);
  });

  it("limits the requests at once", async () => {
    const { requests, ask } = setup(["a", "b", "c", "d"].map((name) => checkout(name)));
    await ask("app");
    expect(requests).toHaveLength(3);
    requests[0]!.reply({ files: [] });
    await flush();
    expect(requests.map(({ path }) => path)).toEqual(["/a", "/b", "/c", "/d"]);
  });

  it("lists a worktree kept inside another checkout once, as its own", async () => {
    const { requests, ask, found } = setup([checkout("main"), checkout("topic", "/main/trees/topic")]);
    await ask("app");
    requests[0]!.reply({
      files: [
        { path: "app.ts", score: 2 },
        { path: "trees/topic/app.ts", score: 2 },
        { path: "../app.ts", score: 2 },
      ],
    });
    requests[1]!.reply({ files: [{ path: "app.ts", score: 1 }] });
    await flush();
    expect(found()).toEqual(["main:app.ts", "topic:app.ts"]);
  });
});

describe("matching a found file against the text typed since", () => {
  it("marks the name, and takes folder terms from the path", () => {
    expect(matchesFile("app/app.ts", "app")).toEqual([0, 1, 2]);
    expect(matchesFile("web/src/main.ts", "web main")).toEqual([0, 1, 2, 3]);
    expect(matchesFile("web/src/main.ts", "web")).toEqual([]);
    expect(matchesFile("web/src/main.ts", "missing")).toBeNull();
  });
});
