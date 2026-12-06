import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { BoardsService } from "../src/app/services/boards";
import { changeTree, diffPaths, type GitRepo, GitService } from "../src/app/services/git";
import { LibraryService } from "../src/app/services/library";
import type { BrowseScope, ProjectsService } from "../src/app/services/projects";
import { Hub } from "../src/hub/hub";
import { Value } from "../src/hub/value";
import {
  BoardCatalogSchema,
  EventSchema,
  GitFileSchema,
  GitMutationReqSchema,
  GitResultSchema,
  LibraryReplySchema,
  RunWhereSchema,
  SessionResultSchema,
  TimerPreviewSchema,
} from "../src/protocol/gen/slopworld_pb";
import type { DaemonSocket, HttpMethod, SocketHandlers, Transport } from "../src/transport/types";
import { gitSectionDiff, gitUntrackedDiff } from "../src/views/readers/pagerCommands";

type Respond = (method: HttpMethod, url: string, body?: Uint8Array) => Promise<Uint8Array> | Uint8Array;

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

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
                payload: { case: "library", value: {} },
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

const settle = () => new Promise<void>((done) => setTimeout(done, 0));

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
    expect(gitSectionDiff("/demo", diffPaths(repo, "a[1]*", true), true)).toContain(
      "--cached -- ':(literal)a[1]*' ':(literal)old/name'",
    );
    expect(diffPaths(repo, "a[1]*", false)).toEqual(["a[1]*"]);
    expect(gitUntrackedDiff("/demo", "new file")).toContain("--no-index -- /dev/null 'new file'");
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
    expect(service.branch(scope)).toBe("1");
    await expect(service.mutate(scope, { case: "discard", value: { path: "same", status: "??" } })).rejects.toThrow(
      "working changes moved",
    );
    await settle();
    expect(service.branch(scope)).toBe("2");
    expect(service.busy.get()).toBe(false);
    hub.stop();
  });

  it("drops a status reply from a replaced connection", async () => {
    const old = deferred<Uint8Array>();
    const hub = await connect(() => old.promise);
    const projects = {
      current: (current: BrowseScope) => current,
      scopes: new Value([scope]),
      selected: new Value([scope]),
    } as unknown as ProjectsService;
    const service = new GitService(hub, projects);
    const read = service.fetch(scope);
    hub.stop();
    hub.start();
    await settle();
    old.resolve(toBinary(GitResultSchema, create(GitResultSchema, { repo: true, root: "/demo", branch: "stale" })));
    await read;
    expect(service.branch(scope)).not.toBe("stale");
    hub.stop();
  });
});

describe("Boards", () => {
  it("keeps the mutation catalog when a pre-commit snapshot arrives late", async () => {
    const old = deferred<Uint8Array>();
    const board = (name: string) =>
      toBinary(BoardCatalogSchema, create(BoardCatalogSchema, { boards: [{ id: "b", name }] }));
    const hub = await connect((method) => (method === "GET" ? old.promise : board("After")));
    const service = new BoardsService(hub);
    const stale = service.catalog.refresh();
    await service.edit({ board: "b", action: "rename-column", column: "c", text: "After" });
    old.resolve(board("Before"));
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

  it("rejects a timer preview after reconnect and keeps the reloaded catalog", async () => {
    const pending = deferred<Uint8Array>();
    let reads = 0;
    const hub = await connect((method) =>
      method === "POST"
        ? pending.promise
        : toBinary(LibraryReplySchema, create(LibraryReplySchema, { library: [{ name: String(++reads) }] })),
    );
    const service = new LibraryService(hub);
    const release = service.watch();
    const result = service.preview({ trigger: "active", schedule: "15min" });
    hub.stop();
    hub.start();
    await Promise.resolve();
    pending.resolve(toBinary(TimerPreviewSchema, create(TimerPreviewSchema, { nextAt: [10n] })));
    await expect(result).rejects.toThrow(/connection changed/i);
    // The new socket's library push triggers the reload.
    await new Promise((done) => setTimeout(done, 0));
    await Promise.resolve();
    expect(service.items.value.get()?.[0]?.name).toBe("2");
    release();
    hub.stop();
  });
});
