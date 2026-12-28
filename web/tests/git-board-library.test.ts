import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BoardsService } from "../src/app/services/boards";
import {
  changeTree,
  committedPaths,
  committedTree,
  diffPaths,
  type GitRepo,
  GitService,
  nodeKey,
} from "../src/app/services/git";
import { LibraryService } from "../src/app/services/library";
import type { BrowseScope, ProjectsService } from "../src/app/services/projects";
import type { FileWatches } from "../src/hub/fileWatches";
import { Hub } from "../src/hub/hub";
import { ManualLiveness } from "../src/hub/liveness";
import { Value } from "../src/hub/value";
import { ManualVisibility } from "../src/platform/pageVisibility";
import {
  BoardCatalogSchema,
  EventSchema,
  GitFileSchema,
  GitMutationReqSchema,
  GitParentSchema,
  GitResultSchema,
  RunWhereSchema,
  SessionResultSchema,
} from "../src/protocol/gen/slopworld_pb";
import type { DaemonSocket, HttpMethod, SocketHandlers, Transport } from "../src/transport/types";
import { deferred, tick } from "./support";

type Respond = (method: HttpMethod, url: string, body?: Uint8Array) => Promise<Uint8Array> | Uint8Array;

async function connect(respond: Respond) {
  const transport: Transport = {
    kind: "browser",
    async http(method, url, body) {
      if (url === "/api/health" || url === "/api/sessions") return new Uint8Array();
      return respond(method, url, body);
    },
    async connect(handlers: SocketHandlers): Promise<DaemonSocket> {
      // Like `send_initial_snapshot`: the library push follows the open socket.
      setTimeout(
        () =>
          handlers.message(
            toBinary(
              EventSchema,
              create(EventSchema, {
                payload: { case: "library", value: { library: [{ name: "pushed" }] } },
              }),
            ),
          ),
        0,
      );
      return { send() {}, close() {} };
    },
  };
  const hub = new Hub(transport);
  hub.start();
  await Promise.resolve();
  return hub;
}

const scope: BrowseScope = {
  project: "demo",
  projectId: "project-id",
  worktree: "tree-id",
  root: "/demo",
  label: "Demo",
  key: "tree",
  name: "tree",
  branch: "",
};

describe("Git changes", () => {
  it("keeps partial staging and an untracked replacement visible on their respective sides", () => {
    const files = ["MM", "D ", "??", "UU"].map((status, index) => create(GitFileSchema, { path: `f${index}`, status }));
    const [staged, unstaged] = changeTree(files);
    expect(staged!.name).toBe("Staged");
    expect(staged!.kids.map(({ status }) => status.pair)).toEqual(["MM", "D "]);
    expect(unstaged!.kids.map(({ status }) => status.pair)).toEqual(["MM", "??", "UU"]);
    expect(unstaged!.kids.map(({ status }) => status.mark)).toEqual(["M", "?", "U"]);
  });

  it("nests sorted changes under their directories", () => {
    const files = ["b/z.txt", "a.txt", "b/c/d.txt"].map((path) => create(GitFileSchema, { path, status: " M" }));
    const [unstaged] = changeTree(files);
    expect(unstaged!.kids.map(({ name, directory }) => [name, directory])).toEqual([
      ["a.txt", false],
      ["b", true],
    ]);
    expect(unstaged!.kids[1]!.kids.map(({ rel }) => rel)).toEqual(["b/c", "b/z.txt"]);
  });

  it("shows an untracked folder Git collapses to 'dir/' as one named folder row with its status", () => {
    const files = [
      create(GitFileSchema, { path: ".claude/worktrees/agent-x/", status: "??" }),
      create(GitFileSchema, { path: "a.txt", status: " M", added: 1n, deleted: 0n }),
    ];
    const [unstaged] = changeTree(files);
    const claude = unstaged!.kids[0]!;
    const worktrees = claude.kids[0]!;
    expect(worktrees.kids).toHaveLength(1);
    const nested = worktrees.kids[0]!;
    expect(nested).toMatchObject({ name: "agent-x", rel: ".claude/worktrees/agent-x", directory: true, kids: [] });
    expect(nested.status.mark).toBe("?");
    expect(nested.added).toBe(-1);
  });

  it("includes literal rename sources only for the selected rename side", () => {
    const repo = {
      changes: new Map([[" a[1]*", create(GitFileSchema, { path: "a[1]*", status: "RM", source: "old/name" })]]),
    } as unknown as GitRepo;
    expect(diffPaths(repo, "a[1]*", true)).toEqual(["a[1]*", "old/name"]);
    expect(diffPaths(repo, "a[1]*", false)).toEqual(["a[1]*"]);
  });

  it("builds a Committed section whose rows only diff and fold apart from the same path unstaged", () => {
    const parent = create(GitParentSchema, {
      name: "main",
      mergeBase: "abc",
      ahead: 2n,
      files: [
        create(GitFileSchema, { path: "src/new.ts", status: "R ", source: "src/old.ts" }),
        create(GitFileSchema, { path: "a.txt", status: "D " }),
      ],
    });
    const section = committedTree(parent)!;
    expect(section).toMatchObject({ name: "Committed · main", committed: true, section: true, staged: false });
    expect(section.kids.map(({ rel }) => rel)).toEqual(["a.txt", "src"]);
    expect(section.kids[0]!.status.present).toBe(false);
    const [unstaged] = changeTree([create(GitFileSchema, { path: "a.txt", status: " M" })]);
    expect(nodeKey(section.kids[0]!)).not.toBe(nodeKey(unstaged!.kids[0]!));
    expect(nodeKey(section)).toBe("§committed");
    expect(committedTree(create(GitParentSchema, { name: "main", mergeBase: "abc" }))).toBeUndefined();

    const state = { changes: new Map(parent.files.map((file) => [file.path, file])) };
    expect(committedPaths(state as never, "src")).toEqual(["src", "src/old.ts"]);
    expect(committedPaths(state as never, "src/new.ts")).toEqual(["src/new.ts", "src/old.ts"]);
  });

  it("reads the parent's line counts in the counts pass for a clean worktree ahead of it", async () => {
    const reply = (counts: boolean) =>
      toBinary(
        GitResultSchema,
        create(GitResultSchema, {
          repo: true,
          root: "/demo",
          branch: "feature",
          countsComplete: true,
          parent: create(GitParentSchema, {
            name: "main",
            mergeBase: "abc",
            ahead: 1n,
            behind: 3n,
            countsComplete: counts,
            added: counts ? 4n : undefined,
            deleted: counts ? 1n : undefined,
            files: [
              create(GitFileSchema, {
                path: "f.txt",
                status: "M ",
                added: counts ? 4n : undefined,
                deleted: counts ? 1n : undefined,
              }),
            ],
          }),
        }),
      );
    const hub = await connect((_method, url) => reply(!url.includes("counts=false")));
    const projects = {
      current: (current: BrowseScope) => current,
      scopes: new Value([scope]),
      selected: new Value([scope]),
    } as unknown as ProjectsService;
    const service = new GitService(hub, projects);
    await service.fetch(scope);
    expect(service.get(scope).parent).toMatchObject({ name: "main", ahead: 1, behind: 3, countsComplete: false });
    await vi.waitFor(() => expect(service.get(scope).parent?.countsComplete).toBe(true));
    const parent = service.get(scope).parent!;
    expect([parent.added, parent.deleted]).toEqual([4, 1]);
    expect(parent.section!.kids[0]).toMatchObject({ rel: "f.txt", added: 4, deleted: 1 });
    hub.stop();
  });

  it("sends its stamp back and neither rebuilds nor recounts an unchanged status", async () => {
    let stamp = "a";
    let failCounts = true;
    const urls: string[] = [];
    const hub = await connect((_method, url) => {
      urls.push(url);
      const query = new URLSearchParams(url.split("?")[1]);
      const counts = query.get("counts") !== "false";
      if (!counts && query.get("stamp") === stamp)
        return toBinary(GitResultSchema, create(GitResultSchema, { repo: true, stamp, unchanged: true }));
      const file = { path: "f.txt", status: " M", ...(counts && { added: 2n, deleted: 1n }) };
      return toBinary(
        GitResultSchema,
        create(GitResultSchema, {
          repo: true,
          root: "/demo",
          branch: "main",
          changed: 1n,
          files: [create(GitFileSchema, file)],
          countsComplete: counts && !failCounts,
          stamp,
        }),
      );
    });
    const projects = {
      current: (current: BrowseScope) => current,
      scopes: new Value([scope]),
      selected: new Value([scope]),
    } as unknown as ProjectsService;
    const service = new GitService(hub, projects);
    const isCount = (url: string) => !url.includes("counts=false");
    const poll = async () => {
      urls.length = 0;
      await service.fetch(scope);
      await tick();
      await tick();
      return [urls.length, urls.filter(isCount).length];
    };

    expect(await poll()).toEqual([2, 1]);
    expect(urls[0]).not.toContain("stamp=");
    // An unfinished count is tried again even though the status is unchanged.
    failCounts = false;
    expect(await poll()).toEqual([2, 1]);
    expect(urls[0]).toContain("stamp=a");
    expect(service.get(scope)).toMatchObject({ branch: "main", countsComplete: true, loading: false });

    const { sections, changes } = service.get(scope);
    expect(await poll()).toEqual([1, 0]);
    expect(service.get(scope).sections).toBe(sections);
    expect(service.get(scope).changes).toBe(changes);
    expect(service.get(scope).sections[0]!.kids[0]).toMatchObject({ added: 2, deleted: 1 });

    // The same row under a new stamp: an edit, so it is counted again.
    stamp = "b";
    expect(await poll()).toEqual([2, 1]);
    expect(await poll()).toEqual([1, 0]);
    hub.stop();
  });

  it("refreshes status after a rejected mutation and sends the snapshot's repository root", async () => {
    let reads = 0;
    const hub = await connect((method, url, body) => {
      if (method === "GET") {
        expect(url.startsWith("/api/git?path=%2Fdemo")).toBe(true);
        return toBinary(
          GitResultSchema,
          create(GitResultSchema, { repo: true, root: "/demo", branch: String(++reads) }),
        );
      }
      const request = fromBinary(GitMutationReqSchema, body!);
      expect(request).toMatchObject({
        project: "demo",
        worktree: "tree-id",
        expectedRoot: "/demo",
        operation: { case: "discard", value: { path: "same", status: "??" } },
      });
      throw new Error("working changes moved");
    });
    const projects = {
      current: (current: BrowseScope) => current,
      scopes: new Value([scope]),
      selected: new Value([scope]),
    } as unknown as ProjectsService;
    const service = new GitService(hub, projects);
    await service.fetch(scope);
    expect(service.known(scope.key)?.branch).toBe("1");
    await expect(service.mutate(scope, { case: "discard", value: { path: "same", status: "??" } })).rejects.toThrow(
      "working changes moved",
    );
    await tick();
    expect(service.known(scope.key)?.branch).toBe("2");
    expect(service.busy.get()).toBe(false);
    hub.stop();
  });

  it("keeps unchanged rows the same objects across polls, replacing only what changed", async () => {
    let edited = false;
    const hub = await connect((_method, url) => {
      const counts = !url.includes("counts=false");
      const files = [
        { path: "a/one.txt", status: " M", added: 1n, deleted: 0n },
        { path: "a/two.txt", status: " M", added: edited ? 9n : 2n, deleted: 0n },
        { path: "b/three.txt", status: "??", added: 3n, deleted: 0n },
      ].map(({ added, deleted, ...file }) => create(GitFileSchema, counts ? { ...file, added, deleted } : file));
      return toBinary(
        GitResultSchema,
        create(GitResultSchema, { repo: true, root: "/demo", changed: 3n, files, countsComplete: counts }),
      );
    });
    const projects = {
      current: (current: BrowseScope) => current,
      scopes: new Value([scope]),
      selected: new Value([scope]),
    } as unknown as ProjectsService;
    const service = new GitService(hub, projects);
    await service.fetch(scope);
    await vi.waitFor(() => expect(service.get(scope).countsComplete).toBe(true));
    const first = service.get(scope).sections;
    await service.fetch(scope);
    await vi.waitFor(() => expect(service.get(scope).countsComplete).toBe(true));
    expect(service.get(scope).sections).toBe(first);

    edited = true;
    await service.fetch(scope);
    await vi.waitFor(() => expect(service.get(scope).sections[0]!.kids[0]!.kids[1]!.added).toBe(9));
    const [unstaged] = service.get(scope).sections;
    const [a, b] = unstaged!.kids;
    expect(unstaged).not.toBe(first[0]);
    expect(a).not.toBe(first[0]!.kids[0]);
    expect(a!.kids[0]).toBe(first[0]!.kids[0]!.kids[0]);
    expect(b).toBe(first[0]!.kids[1]);
    hub.stop();
  });

  it("keeps the shown line counts while a changed file list is counted again", async () => {
    let step = 0;
    const recount = deferred<void>();
    const file = (path: string, status: string, added: bigint, counts: boolean) =>
      create(GitFileSchema, { path, status, ...(counts && { added, deleted: 0n }) });
    const hub = await connect(async (_method, url) => {
      const counts = !url.includes("counts=false");
      if (counts && step === 1) await recount.promise;
      const files = [
        file("a.txt", " M", step ? 5n : 1n, counts),
        file("b.txt", step ? "M " : " M", 2n, counts),
        ...(step ? [file("new.txt", "??", 3n, counts)] : []),
      ];
      const parent = {
        name: "main",
        mergeBase: step ? "2" : "1",
        ahead: 1n,
        countsComplete: counts,
        files: [file("c.txt", "M", 4n, counts), ...(step ? [file("d.txt", "A", 6n, counts)] : [])],
      };
      const changed = BigInt(files.length);
      const reply = { repo: true, root: "/demo", stamp: `${step}`, changed, files, parent, countsComplete: counts };
      return toBinary(GitResultSchema, create(GitResultSchema, reply));
    });
    const projects = {
      current: (current: BrowseScope) => current,
      scopes: new Value([scope]),
      selected: new Value([scope]),
    } as unknown as ProjectsService;
    const service = new GitService(hub, projects);
    const counted = () => {
      const { sections, parent } = service.get(scope);
      return [...sections, parent!.section!].flatMap(({ kids }) => kids.map((kid) => [kid.rel, kid.added]));
    };
    await service.fetch(scope);
    await vi.waitFor(() => expect(service.get(scope).countsComplete).toBe(true));
    expect(counted()).toEqual([
      ["a.txt", 1],
      ["b.txt", 2],
      ["c.txt", 4],
    ]);

    step = 1;
    await service.fetch(scope);
    expect(service.get(scope).countsComplete).toBe(false);
    // b.txt moved to Staged and new.txt is new: neither has a count to keep.
    expect(counted()).toEqual([
      ["b.txt", -1],
      ["a.txt", 1],
      ["new.txt", -1],
      ["c.txt", 4],
      ["d.txt", -1],
    ]);
    recount.resolve();
    await vi.waitFor(() => expect(service.get(scope).countsComplete).toBe(true));
    expect(counted().map(([, added]) => added)).toEqual([2, 5, 3, 4, 6]);
    hub.stop();
  });

  it("tells a deleted file's row from the folder that replaced it", () => {
    const [unstaged] = changeTree([
      create(GitFileSchema, { path: "a", status: " D" }),
      create(GitFileSchema, { path: "a/", status: "??" }),
    ]);
    expect(new Set(unstaged!.kids.map(nodeKey)).size).toBe(2);
  });

  it("drops a status reply from a replaced connection, and the next poll reads again", async () => {
    const old = deferred<Uint8Array>();
    let reads = 0;
    const hub = await connect(() =>
      ++reads === 1
        ? old.promise
        : toBinary(GitResultSchema, create(GitResultSchema, { repo: true, root: "/demo", branch: "fresh" })),
    );
    const projects = {
      current: (current: BrowseScope) => current,
      scopes: new Value([scope]),
      selected: new Value([scope]),
    } as unknown as ProjectsService;
    const service = new GitService(hub, projects);
    const read = service.fetch(scope);
    hub.stop();
    hub.start();
    await tick();
    old.resolve(toBinary(GitResultSchema, create(GitResultSchema, { repo: true, root: "/demo", branch: "stale" })));
    await read;
    expect(service.known(scope.key)?.branch).not.toBe("stale");
    expect(service.get(scope).loading).toBe(false);
    service.refreshIfDue([scope]);
    await vi.waitFor(() => expect(service.known(scope.key)?.branch).toBe("fresh"));
    expect(reads).toBe(2);
    hub.stop();
  });
});

describe("following checkouts", () => {
  beforeEach(() => vi.useFakeTimers({ toFake: ["Date"] }));
  afterEach(() => vi.useRealTimers());

  it("reads a watched checkout on reports and once a minute, and an unwatched one every five seconds", async () => {
    let reads = 0;
    const replies: (() => void)[] = [];
    let hold = false;
    const reply = toBinary(GitResultSchema, create(GitResultSchema, { repo: true, root: "/demo", branch: "main" }));
    const hub = await connect(async () => {
      reads++;
      if (hold) await new Promise<void>((resolve) => replies.push(resolve));
      return reply;
    });
    let watched = false;
    let report = () => {};
    const release = vi.fn();
    const watches = {
      watched: () => watched,
      watch: (kind: string, path: string, listener: () => void) => {
        expect([kind, path]).toEqual(["checkout", scope.root]);
        report = listener;
        return release;
      },
    } as unknown as FileWatches;
    const projects = {
      current: (current: BrowseScope) => current,
      scopes: new Value([scope]),
      selected: new Value([scope]),
    } as unknown as ProjectsService;
    const service = new GitService(hub, projects, watches);
    const tickAfter = async (ms: number) => {
      vi.setSystemTime(Date.now() + ms);
      service.follow([scope]);
      await tick();
    };
    await tickAfter(0);
    expect(reads).toBe(1);
    await tickAfter(5_001);
    expect(reads).toBe(2);

    watched = true;
    await tickAfter(50_000);
    expect(reads).toBe(2);
    report();
    await tick();
    expect(reads).toBe(3);

    // A report during a read may be about something that read missed.
    hold = true;
    report();
    await tick();
    report();
    await tick();
    expect(reads).toBe(4);
    hold = false;
    replies[0]!();
    await tick();
    await tickAfter(1_000);
    expect(reads).toBe(5);

    await tickAfter(60_001);
    expect(reads).toBe(6);
    service.follow([]);
    expect(release).toHaveBeenCalledTimes(1);
    hub.stop();
  });

  it("reads a watched checkout every five seconds until its line counts arrive", async () => {
    let countsComplete = false;
    let polls = 0;
    const hub = await connect((_method, url) => {
      const query = new URLSearchParams(url.split("?")[1]);
      const counts = query.get("counts") !== "false";
      if (!counts) polls++;
      if (query.get("stamp") === "a")
        return toBinary(GitResultSchema, create(GitResultSchema, { repo: true, stamp: "a", unchanged: true }));
      const result = { repo: true, root: "/demo", branch: "main", changed: 1n, stamp: "a" };
      const files = [create(GitFileSchema, { path: "f.txt", status: " M" })];
      return toBinary(
        GitResultSchema,
        create(GitResultSchema, { ...result, files, countsComplete: counts && countsComplete }),
      );
    });
    const watches = { watched: () => true, watch: () => () => {} } as unknown as FileWatches;
    const projects = {
      current: (current: BrowseScope) => current,
      scopes: new Value([scope]),
      selected: new Value([scope]),
    } as unknown as ProjectsService;
    const service = new GitService(hub, projects, watches);
    const pollsAfter = async (ms: number) => {
      polls = 0;
      vi.setSystemTime(Date.now() + ms);
      service.follow([scope]);
      await tick();
      await tick();
      return polls;
    };
    expect(await pollsAfter(0)).toBe(1);
    expect(await pollsAfter(5_001)).toBe(1);
    countsComplete = true;
    expect(await pollsAfter(5_001)).toBe(1);
    expect(service.get(scope).countsComplete).toBe(true);
    expect(await pollsAfter(50_000)).toBe(0);
    hub.stop();
  });

  it("gives up on line counts that never complete and keeps the watched cadence", async () => {
    let polls = 0;
    let counts = 0;
    let stamp = "a";
    const hub = await connect((_method, url) => {
      const query = new URLSearchParams(url.split("?")[1]);
      const counting = query.get("counts") !== "false";
      if (counting) counts++;
      else polls++;
      if (!counting && query.get("stamp") === stamp)
        return toBinary(GitResultSchema, create(GitResultSchema, { repo: true, stamp, unchanged: true }));
      const result = { repo: true, root: "/demo", branch: "main", changed: 1n, stamp };
      const files = [create(GitFileSchema, { path: "f.txt", status: " M" })];
      // An unreadable untracked file: the daemon never completes the count.
      return toBinary(GitResultSchema, create(GitResultSchema, { ...result, files, countsComplete: false }));
    });
    const watches = { watched: () => true, watch: () => () => {} } as unknown as FileWatches;
    const projects = {
      current: (current: BrowseScope) => current,
      scopes: new Value([scope]),
      selected: new Value([scope]),
    } as unknown as ProjectsService;
    const service = new GitService(hub, projects, watches);
    const advance = async (ms: number) => {
      polls = 0;
      counts = 0;
      vi.setSystemTime(Date.now() + ms);
      service.follow([scope]);
      await tick();
      await tick();
      return { polls, counts };
    };
    expect(await advance(0)).toEqual({ polls: 1, counts: 1 });
    expect(await advance(5_001)).toEqual({ polls: 1, counts: 1 });
    expect(await advance(5_001)).toEqual({ polls: 1, counts: 1 });
    // Three incomplete passes on one stamp: the partial counts stand until the stamp moves.
    expect(service.get(scope).countsComplete).toBe(false);
    expect(await advance(5_001)).toEqual({ polls: 0, counts: 0 });
    expect(await advance(55_000)).toEqual({ polls: 1, counts: 0 });
    stamp = "b";
    expect(await advance(60_001)).toEqual({ polls: 1, counts: 1 });
    expect(await advance(5_001)).toEqual({ polls: 1, counts: 1 });
    hub.stop();
  });
});

describe("Boards", () => {
  it("reads the catalog again after an edit, behind a pre-commit read still in flight", async () => {
    const old = deferred<Uint8Array>();
    const board = (name: string) =>
      toBinary(BoardCatalogSchema, create(BoardCatalogSchema, { boards: [{ id: "b", name }] }));
    let gets = 0;
    // The edit reply carries only what the edit touched; the view never shows it.
    const hub = await connect((method) =>
      method === "GET" ? (gets++ === 0 ? old.promise : board("After")) : board("Edit reply"),
    );
    const service = new BoardsService(hub);
    const stale = service.catalog.refresh();
    const edit = service.edit({ board: "b", action: "rename-column", column: "c", text: "After" });
    // The edit's read joins one trailing read that starts once the pre-commit read settles,
    // so it was served after the commit and the pre-commit reply can never land last.
    await new Promise((done) => setTimeout(done, 0));
    expect(gets).toBe(1);
    expect(service.busy.get()).toBe(true);
    old.resolve(board("Before"));
    await edit;
    expect(gets).toBe(2);
    expect(service.busy.get()).toBe(false);
    expect(service.catalog.value.get()?.boards[0]?.name).toBe("After");
    await stale;
    expect(service.catalog.value.get()?.boards[0]?.name).toBe("After");
    hub.stop();
  });

  it("refreshes the board after reconnect and rejects a reply from the old connection", async () => {
    const oldMutation = deferred<Uint8Array>();
    let reads = 0;
    const board = (name: string) =>
      toBinary(BoardCatalogSchema, create(BoardCatalogSchema, { boards: [{ id: "b", name }] }));
    const hub = await connect((method) => (method === "GET" ? board(String(++reads)) : oldMutation.promise));
    const service = new BoardsService(hub);
    const release = service.watch();
    const write = service.edit({ action: "remove-card", board: "b", card: "c" });
    hub.stop();
    hub.start();
    await Promise.resolve();
    oldMutation.resolve(board("Old connection"));
    await expect(write).rejects.toThrow(/connection changed/i);
    expect(service.catalog.value.get()?.boards[0]?.name).toBe("2");
    expect(service.busy.get()).toBe(false);
    release();
    hub.stop();
  });
});

describe("Board polling", () => {
  const board = toBinary(BoardCatalogSchema, create(BoardCatalogSchema, { boards: [{ id: "b", name: "B" }] }));

  async function polled(page: ManualVisibility) {
    const reads: string[] = [];
    const transport: Transport = {
      kind: "browser",
      async http(_method, url) {
        if (url === "/api/health" || url === "/api/sessions") return new Uint8Array();
        reads.push(url);
        return board;
      },
      async connect(): Promise<DaemonSocket> {
        return { send() {}, close() {} };
      },
    };
    const hub = new Hub(transport, undefined, page, new ManualLiveness());
    hub.start();
    await Promise.resolve();
    return { hub, reads, service: new BoardsService(hub) };
  }

  it("polls only while the page is shown and catches up once when it shows again", async () => {
    vi.useFakeTimers();
    try {
      const page = new ManualVisibility(true);
      const { hub, reads, service } = await polled(page);
      const release = service.watch();
      await vi.advanceTimersByTimeAsync(0);
      const first = reads.length;
      await vi.advanceTimersByTimeAsync(15_000);
      expect(reads.length).toBe(first);
      page.set(false);
      await vi.advanceTimersByTimeAsync(0);
      expect(reads.length).toBe(first + 1);
      await vi.advanceTimersByTimeAsync(1500);
      expect(reads.length).toBe(first + 2);
      release();
      await vi.advanceTimersByTimeAsync(15_000);
      expect(reads.length).toBe(first + 2);
      hub.stop();
    } finally {
      vi.useRealTimers();
    }
  });

  it("reads a task reader's cards with the task filter, not the whole catalog", async () => {
    vi.useFakeTimers();
    try {
      const { hub, reads, service } = await polled(new ManualVisibility());
      const watched = service.watchTask("t-1");
      await vi.advanceTimersByTimeAsync(1500);
      expect(reads.length).toBeGreaterThan(0);
      expect(reads.every((url) => url === "/api/boards?task=t-1")).toBe(true);
      expect(watched.value.get()?.boards[0]?.name).toBe("B");
      watched.release();
      const count = reads.length;
      await vi.advanceTimersByTimeAsync(15_000);
      expect(reads.length).toBe(count);
      hub.stop();
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps the held catalog while its revision is current and replaces it once it changes", async () => {
    const daemon = { revision: "s-1", name: "First" };
    const reads: string[] = [];
    const hub = await connect((_method, url) => {
      reads.push(url);
      const since = new URL(url, "http://daemon").searchParams.get("since");
      const reply =
        since === daemon.revision
          ? { revision: daemon.revision, unchanged: true }
          : { revision: daemon.revision, boards: [{ id: "b", name: daemon.name }] };
      return toBinary(BoardCatalogSchema, create(BoardCatalogSchema, reply));
    });
    const service = new BoardsService(hub);
    const release = service.watch();
    await service.catalog.refresh();
    const held = service.catalog.value.get();
    // The watch's own read is in flight, so the refresh joins one trailing read behind it.
    expect(reads.slice(0, 2)).toEqual(["/api/boards?summary=true", "/api/boards?since=s-1&summary=true&delta=true"]);
    expect(held?.boards[0]?.name).toBe("First");

    await service.catalog.refresh();
    expect(reads.at(-1)).toBe("/api/boards?since=s-1&summary=true&delta=true");
    expect(service.catalog.value.get()).toBe(held);

    // A restarted daemon keeps the stored revision, so the held catalog stays current.
    hub.stop();
    hub.start();
    await Promise.resolve();
    await service.catalog.refresh();
    expect(reads.at(-1)).toBe("/api/boards?since=s-1&summary=true&delta=true");
    expect(service.catalog.value.get()).toBe(held);

    Object.assign(daemon, { revision: "s-2", name: "Second" });
    await service.catalog.refresh();
    expect(service.catalog.value.get()?.boards[0]?.name).toBe("Second");
    expect(service.catalog.value.get()?.revision).toBe("s-2");

    const watched = service.watchTask("t-1");
    await vi.waitFor(() => expect(watched.value.get()?.revision).toBe("s-2"));
    expect(reads.at(-1)).toBe("/api/boards?task=t-1");
    watched.release();
    release();
    hub.stop();
  });
});

describe("Library", () => {
  it("passes the selected worktree to RunWhere", async () => {
    const hub = await connect((method, url, body) => {
      expect(method).toBe("POST");
      expect(url).toBe("/api/library/Review%20changes/run");
      expect(fromBinary(RunWhereSchema, body!)).toMatchObject({ project: "demo", worktree: "tree-id", temp: false });
      return toBinary(SessionResultSchema, create(SessionResultSchema, { session: "review-changes" }));
    });
    await expect(new LibraryService(hub).run("Review changes", { project: "demo", worktree: "tree-id" })).resolves.toBe(
      "review-changes",
    );
    hub.stop();
  });
});
