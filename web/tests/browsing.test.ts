import { create, type MessageInitShape, toBinary } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { checkoutPath, FilesService } from "../src/app/services/files";
import type { PreferenceLayer } from "../src/app/services/preferences";
import { ProjectsService } from "../src/app/services/projects";
import { SearchService } from "../src/app/services/search";
import { Hub } from "../src/hub/hub";
import { Value } from "../src/hub/value";
import {
  BrowseResultSchema,
  type ClientMessage,
  EventSchema,
  type FilesChangedSchema,
  ProjectsReplySchema,
  SearchResultSchema,
  SessionViewSchema,
} from "../src/protocol/gen/slopworld_pb";
import type { DaemonSocket, HttpMethod, SocketHandlers, Transport } from "../src/transport/types";
import { fileActionCommand } from "../src/views/files/fileActionCommands";
import "../src/sidebar/index";
import { sidebarTabs } from "../src/sidebar/registry";
import { flatten, sessionOrder } from "../src/sidebar/tree/nodes";
import { agentTree } from "../src/sidebar/tree/policy";
import "../src/views/index";
import { parseLineTarget, resolveRelative } from "../src/views/readers/targets";
import { viewDefinition } from "../src/views/registry";
import { fromBinaryClient } from "./support";

function deferred<T>() {
  let resolve!: (result: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

function matches(path: string, text: string): Uint8Array {
  return toBinary(
    SearchResultSchema,
    create(SearchResultSchema, {
      path,
      matches: [{ path: "src/main.rs", line: 4n, column: 1n, text }],
    }),
  );
}

class BrowseTransport implements Transport {
  readonly kind = "browser";
  readonly searchRequests: URLSearchParams[] = [];
  /** The abort signal of each search request, in order. */
  readonly searchSignals: (AbortSignal | undefined)[] = [];
  readonly directories: string[] = [];
  /** Catalog reads over HTTP; pushes cost none. */
  catalogReads = 0;
  /** The connect snapshot waits for this before it is pushed. */
  snapshotGate: Promise<void> | null = null;
  failCatalog = false;
  /** The catalog as the daemon pushes it and answers `GET /api/projects?checkouts=true`. */
  catalog = () =>
    create(ProjectsReplySchema, {
      projects: [{ id: "project-id", name: "repo", dir: this.root }],
      checkouts: [
        {
          project: "repo",
          worktrees: this.worktrees.map((id) => ({
            id,
            projectId: "project-id",
            name: id,
            path: id === "main" ? this.root : this.root + "-" + id,
            phase: this.phase,
            branch: id === "main" ? this.branch : id,
          })),
        },
      ],
    });
  projectList = (): Promise<Uint8Array> => {
    if (this.failCatalog) return Promise.reject(new Error("catalog unavailable"));
    return Promise.resolve(toBinary(ProjectsReplySchema, this.catalog()));
  };
  root = "/repo";
  worktrees = ["main"];
  phase = "ready";
  /** The main checkout's branch; other worktrees are on a branch named after them. */
  branch = "main";
  failMutation = false;
  failBrowse = false;
  emptyDirs: string[] = [];
  #handlers: SocketHandlers | undefined;
  readonly #sent: ClientMessage["payload"][] = [];

  filesChanged(value: MessageInitShape<typeof FilesChangedSchema>): void {
    this.#handlers!.message(toBinary(EventSchema, create(EventSchema, { payload: { case: "filesChanged", value } })));
  }

  /** The daemon's `projects` push after a project or worktree change. */
  pushCatalog(handlers = this.#handlers!): void {
    handlers.message(
      toBinary(EventSchema, create(EventSchema, { payload: { case: "projects", value: this.catalog() } })),
    );
  }

  watching() {
    const last = this.#sent.filter((payload) => payload.case === "watch").at(-1);
    return last?.case === "watch" ? { directories: last.value.directories, files: last.value.files } : undefined;
  }

  search = (query: URLSearchParams) => Promise.resolve(matches(query.get("path")!, query.get("q")!));

  async http(
    method: HttpMethod,
    target: string,
    _body?: Uint8Array,
    _keepalive?: boolean,
    _caller?: string,
    signal?: AbortSignal,
  ): Promise<Uint8Array> {
    const url = new URL(target, "http://example.test");
    switch (url.pathname) {
      case "/api/projects":
        // Without `checkouts` the daemon answers projects only.
        expect(url.searchParams.get("checkouts")).toBe("true");
        this.catalogReads++;
        return this.projectList();
      case "/api/search":
        this.searchRequests.push(url.searchParams);
        this.searchSignals.push(signal);
        return this.search(url.searchParams);
      case "/api/browse": {
        const path = url.searchParams.get("path")!;
        this.directories.push(path);
        if (this.failBrowse) throw new Error("too slow");
        return toBinary(
          BrowseResultSchema,
          create(BrowseResultSchema, { path, files: ["main.rs"], emptyDirs: this.emptyDirs }),
        );
      }
      case "/api/files":
        if (this.failMutation && method !== "GET") throw new Error("permission denied");
    }
    return new Uint8Array();
  }

  async connect(handlers: SocketHandlers): Promise<DaemonSocket> {
    this.#handlers = handlers;
    // Like `send_initial_snapshot`: the projects push follows the open socket.
    const push = () => setTimeout(() => this.pushCatalog(handlers), 0);
    if (this.snapshotGate) void this.snapshotGate.then(push);
    else push();
    return { send: (bytes) => void this.#sent.push(fromBinaryClient(bytes).payload), close() {} };
  }
}

const tick = () => new Promise<void>((done) => setTimeout(done, 0));

async function setup(transport = new BrowseTransport()) {
  const hub = new Hub(transport);
  const layers = new Value<{ device: PreferenceLayer; shared: PreferenceLayer }>({ device: {}, shared: {} });
  const projects = new ProjectsService(hub, {
    layers,
    set(scope, key, value) {
      const current = layers.get();
      layers.set({ ...current, [scope]: { ...current[scope], [key]: value } });
    },
  });
  const files = new FilesService(hub, projects);
  const search = new SearchService(hub, projects, files);
  hub.start();
  await tick();
  return { transport, hub, projects, search, files };
}

describe("shared checkout browsing", () => {
  it("registers the Files and Search shortcuts and both pane views", () => {
    const tabs = sidebarTabs();
    expect(tabs.find((tab) => tab.id === "files")?.key).toBe("F2");
    expect(tabs.find((tab) => tab.id === "search")?.key).toBe("F4");
    expect(viewDefinition("projects")).toBeDefined();
    expect(viewDefinition("reader")).toBeDefined();
  });

  it("applies the connect snapshot and later pushes without reading the catalog", async () => {
    const { transport, hub, projects } = await setup();
    expect(projects.hasCurrentCatalog()).toBe(true);
    expect(projects.selected.get().map(({ worktree }) => worktree)).toEqual(["main"]);
    transport.worktrees.push("topic");
    transport.pushCatalog();
    expect(projects.selected.get().map(({ worktree }) => worktree)).toEqual(["main", "topic"]);
    expect(projects.selected.get()[1]?.branch).toBe("topic");
    hub.reconnect("test");
    for (let i = 0; i < 5; i++) await tick();
    expect(projects.hasCurrentCatalog()).toBe(true);
    expect(transport.catalogReads).toBe(0);
  });

  it("shows every ready checkout of a project, including ones created later", async () => {
    const { transport, projects } = await setup();
    const worktrees = () => projects.selected.get().map(({ worktree }) => worktree);
    expect(worktrees()).toEqual(["main"]);
    transport.worktrees.push("topic");
    await projects.catalog.refresh();
    expect(worktrees()).toEqual(["main", "topic"]);
  });

  it("hides a filtered project with its checkouts and shows it again on reveal", async () => {
    const { projects, transport, search, files } = await setup();
    transport.worktrees.push("topic");
    await projects.catalog.refresh();
    const [main, topic] = projects.scopes.get();
    expect(projects.selected.get()).toEqual([main, topic]);
    search.retain();
    search.update({ q: "needle" });
    search.submit();
    await tick();

    projects.toggleProject("project-id");
    expect(projects.projectVisibility()("repo")).toBe(false);
    expect(projects.projectVisibility()("")).toBe(true);
    expect(projects.selected.get()).toEqual([]);
    expect(search.results.value.get()).toEqual([]);
    projects.toggleProject("project-id");
    expect(projects.selected.get()).toEqual([main, topic]);

    projects.setProjectFilter([]);
    expect(projects.projectVisibility()("")).toBe(true);
    files.reveal({ scope: topic!, path: "src/main.rs" });
    expect(projects.projectFilter.get()).toEqual(["project-id"]);
    expect(projects.selected.get()).toEqual([main, topic]);
  });

  it("keeps temporary Library agents with loose sessions in the tree and its keyboard order", async () => {
    const { projects } = await setup();
    const sessions = [
      create(SessionViewSchema, { name: "loose", host: true, ephemeral: true }),
      create(SessionViewSchema, { name: "temporary", project: "generated", ephemeral: true }),
      create(SessionViewSchema, { name: "scoped", project: "repo", ephemeral: true }),
    ];
    const order = () =>
      sessionOrder(
        flatten(
          agentTree({
            sessions,
            projects: ["repo"],
            projectVisible: projects.projectVisibility(),
          }),
          new Set(),
        ),
      );

    projects.toggleProject("project-id");
    expect(order()).toEqual(["loose", "temporary"]);
    projects.toggleProject("project-id");
    expect(order()).toEqual(["loose", "temporary", "scoped"]);
  });

  it("requires a current catalog before expanding All into individual project IDs", async () => {
    const transport = new BrowseTransport();
    let pending = deferred<void>();
    transport.snapshotGate = pending.promise;
    const { projects, hub } = await setup(transport);
    for (const reconnect of [false, true]) {
      if (reconnect) {
        hub.stop();
        pending = deferred<void>();
        transport.snapshotGate = pending.promise;
        hub.start();
        await tick();
      }
      expect(projects.hasCurrentCatalog()).toBe(false);
      projects.toggleProject("project-id");
      expect(projects.projectFilter.get()).toBeNull();
      pending.resolve();
      await tick();
      await tick();
      expect(projects.hasCurrentCatalog()).toBe(true);
      projects.toggleProject("project-id");
      expect(projects.projectFilter.get()).toEqual([]);
      projects.setProjectFilter(null);
    }
  });

  it("rejects late search replies and reruns the submitted options when the scope changes", async () => {
    const { transport, projects, search } = await setup();
    const old = deferred<Uint8Array>();
    transport.search = (query) =>
      query.get("q") === "old" ? old.promise : Promise.resolve(matches(query.get("path")!, "new result"));
    search.retain();
    search.update({ q: "old" });
    search.submit();
    search.update({ q: "new", include: "src", useInclude: true });
    search.submit();
    search.update({ q: "unsubmitted draft", useInclude: false });
    await tick();
    old.resolve(matches("/repo", "stale result"));
    await tick();
    expect(search.results.value.get()?.[0]?.matches[0]?.text).toBe("new result");
    transport.worktrees.push("topic");
    await projects.catalog.refresh();
    await tick();
    expect(transport.searchRequests.at(-1)?.get("q")).toBe("new");
    expect(transport.searchRequests.at(-1)?.get("include")).toBe("src");
    expect(search.draft.get().q).toBe("unsubmitted draft");
  });

  it("aborts a search in flight when another starts or the tab closes, and reruns it on reopen", async () => {
    const { transport, search } = await setup();
    const pending = deferred<Uint8Array>();
    transport.search = () => pending.promise;
    const release = search.retain();
    search.update({ q: "needle" });
    search.submit();
    search.update({ case: true });
    search.submit();
    await tick();
    expect(transport.searchSignals.map((signal) => signal?.aborted)).toEqual([true, false]);

    release();
    expect(transport.searchSignals[1]?.aborted).toBe(true);
    expect(search.results.loading.get()).toBe(false);
    expect(search.results.value.get()).toEqual([]);

    transport.search = (query) => Promise.resolve(matches(query.get("path")!, "rerun"));
    const again = search.retain();
    await tick();
    expect(transport.searchRequests.at(-1)?.get("case")).toBe("true");
    expect(search.results.value.get()?.[0]?.matches[0]?.text).toBe("rerun");
    // A finished search is kept through closing and reopening, without another request.
    again();
    search.retain();
    await tick();
    expect(transport.searchRequests).toHaveLength(3);
    expect(search.results.value.get()?.[0]?.matches[0]?.text).toBe("rerun");
  });

  it("waits for Search to reopen before rerunning a canceled scan for new checkouts or a new connection", async () => {
    const { transport, hub, projects, search } = await setup();
    const pending = deferred<Uint8Array>();
    transport.search = () => pending.promise;
    const release = search.retain();
    search.update({ q: "needle" });
    search.submit();
    release();
    expect(transport.searchSignals[0]?.aborted).toBe(true);
    transport.search = (query) => Promise.resolve(matches(query.get("path")!, "rerun"));

    transport.worktrees.push("topic");
    await projects.catalog.refresh();
    hub.stop();
    hub.start();
    await tick();
    expect(projects.hasCurrentCatalog()).toBe(true);
    expect(transport.searchRequests.map((query) => query.get("path"))).toEqual(["/repo"]);

    const reopen = search.retain();
    await tick();
    expect(transport.searchRequests.map((query) => query.get("path"))).toEqual(["/repo", "/repo", "/repo-topic"]);
    expect(search.results.value.get()?.map((group) => group.matches[0]?.text)).toEqual(["rerun", "rerun"]);
    reopen();
    hub.stop();
  });

  it("waits for the new catalog before searching again after reconnect", async () => {
    const { transport, hub, projects, search } = await setup();
    const old = deferred<Uint8Array>();
    transport.search = () => old.promise;
    search.retain();
    search.update({ q: "needle" });
    search.submit();
    hub.stop();
    transport.root = "/moved";
    transport.search = (query) => Promise.resolve(matches(query.get("path")!, "new checkout"));
    hub.start();
    await tick();
    old.resolve(matches("/repo", "old checkout"));
    await tick();
    expect(projects.selected.get()[0]?.root).toBe("/moved");
    expect(transport.searchRequests.map((query) => query.get("path"))).toEqual(["/repo", "/moved"]);
    expect(search.results.value.get()?.[0]?.matches[0]?.text).toBe("new checkout");
  });

  it("keeps scopes, a submitted search and open listings through a catalog read with the same checkouts", async () => {
    const { transport, hub, projects, search, files } = await setup();
    transport.worktrees.push("topic");
    await projects.catalog.refresh();
    const release = files.listing({ scope: projects.selected.get()[0]!, path: "" }).retain();
    search.retain();
    search.update({ q: "needle" });
    search.submit();
    await tick();
    const scopes = projects.scopes.get();
    const selected = projects.selected.get();
    const known = projects.knownScopes.get();
    const results = search.results.value.get();
    const searches = transport.searchRequests.length;
    const reads = transport.directories.length;

    // A projects push after an unrelated worktree event reads the same catalog again.
    await projects.catalog.refresh();
    await tick();
    expect(projects.scopes.get()).toBe(scopes);
    expect(projects.selected.get()).toBe(selected);
    expect(projects.knownScopes.get()).toBe(known);
    expect(search.results.value.get()).toBe(results);
    expect(transport.searchRequests).toHaveLength(searches);
    expect(transport.directories).toHaveLength(reads);

    // A branch switch changes the checkout but not the directories a search covers.
    transport.branch = "topic";
    await projects.catalog.refresh();
    await tick();
    expect(projects.selected.get()[0]?.branch).toBe("topic");
    expect(projects.selected.get()[1]).toBe(selected[1]);
    expect(search.results.value.get()).toBe(results);
    expect(transport.searchRequests).toHaveLength(searches);

    // A reconnect with the same checkouts still searches and lists again, once.
    hub.reconnect("test");
    for (let i = 0; i < 5; i++) await tick();
    expect(transport.searchRequests).toHaveLength(searches + 2);
    expect(transport.directories).toHaveLength(reads + 2);
    release();
  });

  it("surfaces a failed catalog read, keeps the checkouts and recovers on retry", async () => {
    const { transport, projects } = await setup();
    transport.failCatalog = true;
    await projects.catalog.refresh();
    expect(projects.catalog.error.get()).toContain("catalog unavailable");
    expect(projects.selected.get()).toHaveLength(1);
    transport.failCatalog = false;
    transport.worktrees.push("topic");
    await projects.catalog.refresh();
    expect(projects.catalog.error.get()).toBeNull();
    expect(projects.selected.get()).toHaveLength(2);
  });

  it("explains an empty checkout list while the daemon is still creating one, but not for an interrupted move", async () => {
    const { transport, projects } = await setup();
    transport.phase = "allocating";
    await projects.catalog.refresh();
    expect(projects.emptyReason()).toBe("Loading checkouts…");
    // A persisted relocating record waits for the user; it is not loading.
    transport.phase = "relocating";
    await projects.catalog.refresh();
    expect(projects.emptyReason()).toBe("No ready checkouts are available.");
  });

  it("lists a focused storage folder until a checkout reveal replaces it", async () => {
    const { transport, projects, files } = await setup();
    const [main] = projects.scopes.get();
    files.focusStorage("/state/agents/dev", "dev");
    const storage = projects.storageFocus.get()!;
    expect(storage).toMatchObject({ key: "storage:/state/agents/dev", label: "dev", project: "" });
    expect(projects.knownScopes.get()).toEqual([main, storage]);
    // Storage stays out of the browse selection that Git and Search follow.
    expect(projects.selected.get()).toEqual([main]);
    const listing = files.listing({ scope: storage, path: "" });
    const release = listing.retain();
    await tick();
    expect(transport.directories).toEqual(["/state/agents/dev"]);
    release();

    files.reveal({ scope: main!, path: "src" });
    expect(projects.storageFocus.get()).toBeNull();
    expect(projects.knownScopes.get()).toEqual([main]);
    expect(() => projects.current(storage)).toThrow("no longer shown");
  });

  it("loads only retained directories and refreshes after a failed write", async () => {
    const { transport, projects, files } = await setup();
    const scope = projects.selected.get()[0]!;
    const listing = files.listing({ scope, path: "" });
    expect(transport.directories).toEqual([]);
    const release = listing.retain();
    await tick();
    expect(listing.resource.value.get()?.files).toEqual(["main.rs"]);
    transport.failMutation = true;
    await expect(files.mutate({ scope, path: "main.rs" }, "PUT", "next.rs")).rejects.toThrow("permission denied");
    await tick();
    expect(transport.directories).toEqual(["/repo", "/repo"]);
    expect(listing.resource.value.get()?.files).toEqual(["main.rs"]);
    release();
    files.refresh();
    expect(transport.directories).toHaveLength(2);
  });

  it("reads a watched folder when it changes, and polls it only until the daemon confirms", async () => {
    const { transport, projects, files } = await setup();
    const scope = projects.selected.get()[0]!;
    transport.emptyDirs = ["empty"];
    const release = files.listing({ scope, path: "" }).retain();
    await tick();
    const reads = () => transport.directories.length;
    expect(reads()).toBe(1);
    expect(transport.watching()).toEqual({ directories: ["/repo", "/repo/empty"], files: ["/repo/.gitignore"] });
    files.poll();
    await tick();
    expect(reads()).toBe(2);
    // The confirmation covers changes made before it: one more read.
    transport.filesChanged({ armed: ["/repo", "/repo/empty", "/repo/.gitignore"] });
    await tick();
    expect(reads()).toBe(3);
    files.poll();
    await tick();
    expect(reads()).toBe(3);

    transport.emptyDirs = [];
    transport.filesChanged({ changed: ["/repo", "/repo/empty"] });
    await tick();
    expect(reads()).toBe(4);
    expect(transport.watching()?.directories).toEqual(["/repo"]);
    transport.filesChanged({ changed: ["/repo/.gitignore"] });
    await tick();
    expect(reads()).toBe(5);

    transport.filesChanged({ lost: ["/repo"] });
    await tick();
    files.poll();
    await tick();
    expect(reads()).toBe(7);
    release();
    await tick();
    expect(transport.watching()).toEqual({ directories: [], files: [] });
  });

  it("polls a watched folder after a failed read", async () => {
    const { transport, projects, files } = await setup();
    const release = files.listing({ scope: projects.selected.get()[0]!, path: "" }).retain();
    await tick();
    transport.filesChanged({ armed: ["/repo"] });
    await tick();
    transport.failBrowse = true;
    transport.filesChanged({ changed: ["/repo"] });
    await tick();
    transport.failBrowse = false;
    const reads = transport.directories.length;
    files.poll();
    await tick();
    files.poll();
    await tick();
    expect(transport.directories).toHaveLength(reads + 1);
    release();
  });

  it("refreshes a shown listing after reconnect only once the catalog is current", async () => {
    const { transport, hub, projects, files } = await setup();
    const scope = projects.selected.get()[0]!;
    const listing = files.listing({ scope, path: "" });
    const release = listing.retain();
    await tick();
    const errors: (string | null)[] = [];
    listing.resource.error.subscribe((error) => errors.push(error));
    const reads = transport.directories.length;
    hub.reconnect("test");
    for (let i = 0; i < 5; i++) await tick();
    expect(errors.filter((error) => error !== null)).toEqual([]);
    expect(transport.directories.length).toBe(reads + 1);
    expect(listing.resource.value.get()?.files).toEqual(["main.rs"]);
    release();
  });

  it("counts a listing's users once per release", async () => {
    const { transport, projects, files } = await setup();
    const scope = projects.selected.get()[0]!;
    const listing = files.listing({ scope, path: "" });
    const first = listing.retain();
    const second = listing.retain();
    await tick();
    const reads = transport.directories.length;
    first();
    first();
    // The second user still shows the folder, so a refresh reaches it.
    files.refresh();
    expect(transport.directories).toHaveLength(reads + 1);
    second();
  });

  it("keeps recently closed listings and evicts the oldest past the limit", async () => {
    const { projects, files } = await setup();
    const scope = projects.selected.get()[0]!;
    const open = (path: string) => {
      const listing = files.listing({ scope, path });
      listing.retain()();
      return listing.resource;
    };
    const oldest = open("d0");
    const shown = files.listing({ scope, path: "kept" });
    const release = shown.retain();
    for (let i = 1; i <= 64; i++) open(`d${i}`);
    // 65 closed listings: the first is gone, the rest and the shown one stay.
    expect(files.listing({ scope, path: "d0" }).resource).not.toBe(oldest);
    expect(files.listing({ scope, path: "d64" }).resource).toBe(open("d64"));
    expect(files.listing({ scope, path: "kept" }).resource).toBe(shown.resource);
    release();
  });
});

describe("file coordinates", () => {
  it("preserves literal filenames and rejects paths outside the checkout", () => {
    expect(checkoutPath("/repo/", " odd # name ")).toBe("/repo/ odd # name ");
    expect(checkoutPath("/", "src/a.rs")).toBe("/src/a.rs");
    expect(checkoutPath("/repo", "../host")).toBeUndefined();
    expect(checkoutPath("/repo", "/host")).toBeUndefined();
    expect(resolveRelative("src/docs", "../../README.md")).toBe("README.md");
    expect(resolveRelative("src", "../../host")).toBeUndefined();
    expect(parseLineTarget("27")).toBe(27);
    expect(parseLineTarget("1e6")).toBeUndefined();
  });

  it("substitutes original file-action tokens once and quotes apostrophes", () => {
    expect(
      fileActionCommand("inspect {{ absolute_path }} {{ relative_path }}", "/repo/{{ relative_path }}", "it's here"),
    ).toBe("inspect '/repo/{{ relative_path }}' 'it'\\''s here'");
  });
});
