import { create, type DescMessage, fromBinary, toBinary } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { DemoDaemon } from "../src/demo/daemon";
import { ROOT, World } from "../src/demo/world";
import { routes } from "../src/protocol/gen/routes";
import type { DaemonHttpError, HttpMethod } from "../src/transport/types";

type Route = keyof typeof routes;

function demo() {
  const daemon = new DemoDaemon();
  const world = new World(daemon);
  const call = async (
    route: Route,
    method: HttpMethod,
    options: {
      body?: Record<string, unknown>;
      params?: Record<string, string>;
      query?: Record<string, string>;
      caller?: string;
    } = {},
  ) => {
    const spec = routes[route] as unknown as { path: string } & Record<string, [DescMessage, DescMessage]>;
    const [request, reply] = spec[method]!;
    const path = spec.path.replace(/:(\w+)/g, (_, key: string) => encodeURIComponent(options.params?.[key] ?? ""));
    const search = options.query ? `?${new URLSearchParams(options.query)}` : "";
    const body = method === "GET" ? undefined : toBinary(request, create(request, options.body ?? {}));
    // biome-ignore lint/suspicious/noExplicitAny: replies are read field by field
    return fromBinary(reply, await daemon.http(method, path + search, body, false, options.caller)) as any;
  };
  const refusal = async (promise: Promise<unknown>) => {
    const error = (await promise.then(
      () => undefined,
      (caught: unknown) => caught,
    )) as DaemonHttpError | undefined;
    return error && { status: error.status, message: error.message };
  };
  const board = (edit: Record<string, unknown>) => call("boards", "POST", { body: { board: "p-slopworld", ...edit } });
  return { daemon, world, call, refusal, board };
}

describe("demo daemon files", () => {
  it("reads and saves exact text, refuses stale saves and tracks the change in Git", async () => {
    const { call, refusal } = demo();
    const path = `${ROOT}/README.md`;
    const read = await call("read", "GET", { query: { path } });
    expect(read.text.endsWith("\n")).toBe(true);
    expect(read.bytes).toBe(BigInt(new TextEncoder().encode(read.text).length));
    const text = `${read.text}One more line, no newline`;
    await call("saveText", "PUT", { body: { root: ROOT, path: "README.md", original: read.text, text } });
    expect((await call("read", "GET", { query: { path } })).text).toBe(text);
    expect(await refusal(call("saveText", "PUT", { body: { path, original: read.text, text: "x" } }))).toEqual({
      status: 409,
      message: "File changed on disk. Copy your edits or reload before saving.",
    });
    const git = await call("git", "GET", { query: { path: ROOT } });
    expect(git.files.find((file: { path: string }) => file.path === "README.md")).toMatchObject({
      status: " M",
      added: 1n,
      deleted: 0n,
    });
    const patch = await call("gitPatch", "POST", { body: { root: ROOT, paths: ["README.md"] } });
    expect(patch.text).toContain("+One more line, no newline");
  });

  it("refuses to create or rename onto an existing path", async () => {
    const { call, refusal } = demo();
    const conflict = await refusal(
      call("files", "POST", { body: { path: `${ROOT}/notes`, name: "README.md", kind: "file" } }),
    );
    expect(conflict).toEqual({ status: 409, message: `A path already exists: ${ROOT}/notes/README.md.` });
    expect(
      await refusal(call("files", "PUT", { body: { path: `${ROOT}/notes/README.md`, name: "sandbox-isolation.md" } })),
    ).toMatchObject({ status: 409 });
    await call("files", "PUT", { body: { path: `${ROOT}/notes`, name: "journal" } });
    const listing = await call("browse", "GET", { query: { path: `${ROOT}/journal` } });
    expect(listing.files).toEqual(["README.md", "sandbox-isolation.md"]);
    expect((await call("read", "GET", { query: { path: `${ROOT}/journal/README.md` } })).text).toContain("# Notes");
  });

  it("keeps each worktree's files apart", async () => {
    const { call } = demo();
    const tree = await call("worktrees", "POST", { body: { project: "slopworld", name: "spike" } });
    const path = `${tree.path}/README.md`;
    const read = await call("read", "GET", { query: { path } });
    await call("saveText", "PUT", { body: { path, original: read.text, text: "changed\n" } });
    expect((await call("read", "GET", { query: { path: `${ROOT}/README.md` } })).text).toBe(read.text);
    const main = await call("git", "GET", { query: { path: ROOT } });
    expect(main.files.map((file: { path: string }) => file.path)).not.toContain("README.md");
    const spike = await call("git", "GET", { query: { path: tree.path } });
    expect(spike.files.map((file: { path: string }) => file.path)).toEqual(["README.md"]);
  });

  it("searches dot paths only when asked, and excludes whole directories", async () => {
    const { call } = demo();
    const search = (query: Record<string, string>) =>
      call("search", "GET", { query: { path: ROOT, ...query } }).then((reply) =>
        reply.matches.map((match: { path: string }) => match.path),
      );
    expect(await search({ q: "node_modules" })).not.toContain(".gitignore");
    expect(await search({ q: "node_modules", hidden: "true" })).toContain(".gitignore");
    const kept = await search({ q: "Bind", exclude: "slopd" });
    expect(kept.length).toBeGreaterThan(0);
    expect(kept.filter((path: string) => path.startsWith("slopd/"))).toEqual([]);
  });
});

describe("demo daemon agents", () => {
  it("saves a new agent's configuration, refuses duplicates and renames in place", async () => {
    const { call, refusal, world } = demo();
    await call("sessionCreate", "POST", {
      body: { name: "scout", project: "slopworld", command: "codex", network: "none", sandbox: ["codex"] },
    });
    expect(await refusal(call("sessionCreate", "POST", { body: { name: "scout" } }))).toEqual({
      status: 409,
      message: "session scout already exists",
    });
    expect(await refusal(call("sessionCreate", "POST", { body: { name: "review-1" } }))).toMatchObject({ status: 409 });
    const config = await call("config", "GET");
    const saved = config.values.session.find((each: { name: string }) => each.name === "scout");
    expect(saved).toMatchObject({ command: "codex", network: "none" });
    await call("sessionUpdate", "PUT", {
      params: { name: "scout" },
      body: { ...saved, name: "ranger", label: "Ranger" },
    });
    const session = world.sessions.find((each) => each.name === "ranger");
    expect(session).toMatchObject({
      id: "s-scout",
      label: "Ranger",
      launch: { stateId: saved.stateId, network: "none" },
    });
    expect(world.configs.map((each) => each.name)).toContain("ranger");
    expect(world.configs.map((each) => each.name)).not.toContain("scout");
  });

  it("starts an agent from a template with its defaults", async () => {
    const { call, world } = demo();
    const reply = await call("templateCreate", "POST", { params: { name: "review" }, body: { project: "slopworld" } });
    expect(reply.session).toBe("review-2");
    expect(world.sessions.find((each) => each.name === "review-2")?.launch).toMatchObject({ command: "codex" });
  });

  it("spawns a worker owned by its caller in its own worktree, which then refuses removal", async () => {
    const { call, refusal, world } = demo();
    const reply = await call("workers", "POST", {
      body: { project: "slopworld", template: "tests", body: "Run it", newWorktree: true, worktreeName: "flaky" },
      caller: "lead",
    });
    expect(reply.task).toMatchObject({ id: "t-119", from: "lead" });
    const worker = world.sessions.find((each) => each.name === reply.worker.name)!;
    expect(worker).toMatchObject({ worktree: "flaky", dir: `${ROOT}/.worktrees/flaky` });
    expect(worker.worker).toMatchObject({ parent: "lead", parentBound: true, taskId: "t-119" });
    const projects = await call("projects", "GET");
    const flaky = projects.checkouts[0].worktrees.find((each: { id: string }) => each.id === "flaky");
    expect(flaky.attachments).toEqual([worker.name]);
    expect(await refusal(call("worktree", "DELETE", { params: { id: "flaky" } }))).toEqual({
      status: 409,
      message: `Worktree remains attached to ${worker.name}. Remove or move these sessions first.`,
    });
    const land = await call("worktreeLand", "POST", { params: { id: "flaky" }, body: { project: "slopworld" } });
    expect(land.landed).toBe(false);
    expect(land.blockers.map((each: { code: string }) => each.code)).toEqual([
      "nothing_to_land",
      "task_running",
      "attached",
    ]);
  });
});

describe("demo daemon worktrees", () => {
  it("refuses names a checkout holds and moves a renamed worktree", async () => {
    const { call, refusal } = demo();
    expect(await refusal(call("worktrees", "POST", { body: { name: "main" } }))).toEqual({
      status: 409,
      message: 'local branch "main" already exists',
    });
    const renamed = await call("worktree", "PUT", { params: { id: "preset-path-check" }, body: { name: "symlinks" } });
    expect(renamed).toMatchObject({ id: "preset-path-check", path: `${ROOT}/.worktrees/symlinks` });
    const registered = await call("worktrees", "POST", { body: { path: "/srv/checkouts/billing" } });
    expect(registered).toMatchObject({ id: "billing", path: "/srv/checkouts/billing", managed: false });
  });

  it("lands a worktree's commits on main", async () => {
    const { call, world } = demo();
    const dry = await call("worktreeLand", "POST", {
      params: { id: "preset-path-check" },
      body: { project: "slopworld", dryRun: true },
    });
    expect(dry).toMatchObject({ landed: false, blockers: [] });
    expect(dry.commits).toHaveLength(2);
    const land = await call("worktreeLand", "POST", {
      params: { id: "preset-path-check" },
      body: { project: "slopworld" },
    });
    expect(land.landed).toBe(true);
    expect(world.worktrees.map((each) => each.id)).toEqual(["main"]);
    expect(world.worktrees[0]!.head).toBe("c27f5d3");
    const notes = await call("read", "GET", { query: { path: `${ROOT}/notes/sandbox-isolation.md` } });
    expect(notes.text).toContain("dangling symlink is skipped");
  });
});

describe("demo daemon board", () => {
  it("never reuses a key, and records activity in the daemon's words", async () => {
    const { board, world } = demo();
    const first = await board({ action: "add-card", column: "todo", text: "One", labels: ["ui"], priority: "low" });
    const made = world.findCard(first.created)!.card;
    expect(made.key).toBe("SW-47");
    expect(made.activity?.map((each) => each.text)).toEqual(["Added to Todo", "Changed the priority", "Added a label"]);
    await board({ action: "remove-card", card: first.created });
    const second = await board({ action: "add-card", column: "todo", text: "Two" });
    expect(world.findCard(second.created)!.card.key).toBe("SW-48");
  });

  it("refuses edits to archived cards and unknown actions", async () => {
    const { board, refusal } = demo();
    await board({ action: "archive-card", card: "SW-45" });
    expect(await refusal(board({ action: "title", card: "SW-45", text: "New" }))).toEqual({
      status: 400,
      message: "card is archived; restore it first",
    });
    expect(await refusal(board({ action: "shuffle", card: "SW-45" }))).toMatchObject({
      message: "unknown board action",
    });
  });

  it("removes a list whose cards are all archived, keeping them", async () => {
    const { board, world } = demo();
    await board({ action: "archive-column", column: "review" });
    await board({ action: "remove-column", column: "review" });
    expect(world.columns.map((each) => each.id)).not.toContain("review");
    expect(world.findCard("SW-40")?.column).toBe("todo");
    await board({ action: "restore-card", card: "SW-40", column: "done" });
    expect(world.cards.done!.at(-1)?.key).toBe("SW-40");
  });

  it("accepts any prefix the daemon does and finds cards by their old keys", async () => {
    const { board, world } = demo();
    await board({ action: "set-prefix", text: "web_2" });
    expect(world.findCard("SW-42")?.card.key).toBe("web_2-42");
    const reply = await board({ action: "comment", card: "SW-42", text: "Hi" });
    const card = reply.boards[0].columns.flatMap((each: { cards: { key: string }[] }) => each.cards);
    expect(card.find((each: { key: string }) => each.key === "web_2-42").commentCount).toBe(4n);
  });
});

describe("demo replay", () => {
  it("puts files, worktrees and agents back", async () => {
    const { call, world, daemon } = demo();
    const initial = world.snapshot();
    const read = await call("read", "GET", { query: { path: `${ROOT}/README.md` } });
    await call("saveText", "PUT", { body: { path: `${ROOT}/README.md`, original: read.text, text: "gone\n" } });
    await call("worktrees", "POST", { body: { name: "spike" } });
    await call("sessionUpdate", "PUT", { params: { name: "lead" }, body: { ...world.configs[0], name: "boss" } });
    expect(daemon.renamedFrom("lead")).toBe(true);
    world.restore(initial);
    expect((await call("read", "GET", { query: { path: `${ROOT}/README.md` } })).text).toBe(read.text);
    expect(world.worktrees.map((each) => each.id)).toEqual(["main", "preset-path-check"]);
    expect(world.sessions.some((each) => each.name === "lead")).toBe(true);
    expect(daemon.renamedFrom("lead")).toBe(false);
  });
});
