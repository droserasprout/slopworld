import { create, type DescMessage, fromBinary, toBinary } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { clearable } from "../src/app/services/runs";
import { DemoDaemon } from "../src/demo/daemon";
import { checkoutOf } from "../src/demo/files";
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
    expect(conflict).toEqual({ status: 400, message: `A path already exists: ${ROOT}/notes/README.md.` });
    expect(
      await refusal(call("files", "PUT", { body: { path: `${ROOT}/notes/README.md`, name: "sandbox-isolation.md" } })),
    ).toMatchObject({ status: 400 });
    expect(await refusal(call("files", "DELETE", { body: { path: `${ROOT}/nowhere.md` } }))).toMatchObject({
      status: 404,
    });
    await call("files", "PUT", { body: { path: `${ROOT}/notes`, name: "journal" } });
    const listing = await call("browse", "GET", { query: { path: `${ROOT}/journal`, files: "true" } });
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

  it("stages, commits what is staged and discards back to the index", async () => {
    const { call, refusal } = demo();
    const status = async () =>
      Object.fromEntries(
        (await call("git", "GET", { query: { path: ROOT } })).files.map((file: { path: string; status: string }) => [
          file.path,
          file.status,
        ]),
      );
    const plan = "slopd/src/sandbox/plan.rs";
    const presets = "slopd/src/sandbox/presets.rs";
    expect(await status()).toMatchObject({ [presets]: "M ", [plan]: " M", "slopd/src/sandbox/presets_tests.rs": "??" });
    // Staged, then edited again: the commit takes the staged text and the edit stays.
    const read = await call("read", "GET", { query: { path: `${ROOT}/${presets}` } });
    await call("saveText", "PUT", {
      body: { path: `${ROOT}/${presets}`, original: read.text, text: `${read.text}// more\n` },
    });
    expect((await status())[presets]).toBe("MM");
    const staged = await call("gitPatch", "POST", { body: { root: ROOT, paths: [presets], mode: "staged" } });
    expect(staged.text).not.toContain("// more");
    await call("git", "POST", { body: { operation: { case: "commit", value: "Fix presets" } } });
    expect((await status())[presets]).toBe(" M");
    expect(await refusal(call("git", "POST", { body: { operation: { case: "commit", value: "Again" } } }))).toEqual({
      status: 400,
      message: "nothing to commit",
    });
    await call("git", "POST", { body: { operation: { case: "discard", value: { path: presets, status: " M" } } } });
    expect((await status())[presets]).toBeUndefined();
    expect((await call("read", "GET", { query: { path: `${ROOT}/${presets}` } })).text).toBe(read.text);
    await call("git", "POST", { body: { operation: { case: "stage", value: { path: plan } } } });
    expect((await status())[plan]).toBe("M ");
    await call("git", "POST", { body: { operation: { case: "unstage", value: { path: plan } } } });
    expect((await status())[plan]).toBe(" M");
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
    expect(
      await refusal(call("sessionUpdate", "PUT", { params: { name: "scout" }, body: { ...saved, name: "ranger" } })),
    ).toEqual({ status: 400, message: "stop scout before renaming it" });
    expect(await refusal(call("session", "DELETE", { params: { name: "scout" } }))).toMatchObject({
      message: "Agent scout is running. Stop it before deleting it.",
    });
    await call("sessionStop", "POST", { params: { name: "scout" } });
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
    const tree = world.worktrees.find((each) => each.name === "flaky")!;
    expect(tree.id).toMatch(/^[0-9a-f]{16}$/);
    expect(worker).toMatchObject({ worktree: tree.id, dir: `${ROOT}/.worktrees/flaky` });
    expect(worker.worker).toMatchObject({ parent: "lead", parentBound: true, taskId: "t-119" });
    const projects = await call("projects", "GET");
    const flaky = projects.checkouts[0].worktrees.find((each: { id: string }) => each.id === tree.id);
    expect(flaky.attachments).toEqual([worker.name]);
    expect(await refusal(call("worktree", "DELETE", { params: { id: tree.id } }))).toEqual({
      status: 409,
      message: `Worktree remains attached to ${worker.name}. Remove or move these sessions first.`,
    });
    const land = await call("worktreeLand", "POST", { params: { id: tree.id }, body: { project: "slopworld" } });
    expect(land.landed).toBe(false);
    expect(land.blockers.map((each: { code: string }) => each.code)).toEqual([
      "nothing_to_land",
      "task_running",
      "attached",
    ]);
  });

  it("spawns from the commit the dialog previewed, and names a blank worktree itself", async () => {
    const { call, world } = demo();
    const preview = await call("worktreePreview", "POST", { body: { project: "slopworld", base: "" } });
    expect(preview.commit).toBe(world.worktrees[0]!.head);
    const reply = await call("workers", "POST", {
      body: { project: "slopworld", template: "tests", body: "Go", newWorktree: true, base: preview.commit },
    });
    const worker = world.sessions.find((each) => each.name === reply.worker.name)!;
    const tree = world.worktrees.find((each) => each.id === worker.worktree)!;
    expect(tree).toMatchObject({ name: tree.id.slice(0, 8), head: preview.commit });
  });

  it("opens an agent's shell in that agent's checkout", async () => {
    const { call, world } = demo();
    const shell = await call("run", "POST", { body: { project: "slopworld", like: "lead" } });
    expect(shell.session).toBe("lead-shell");
    const session = world.sessions.find((each) => each.name === "lead-shell")!;
    const lead = world.sessions.find((each) => each.name === "lead")!;
    expect(session).toMatchObject({ host: false, worktree: lead.worktree ?? "", dir: lead.dir });
  });
});

describe("demo daemon worktrees", () => {
  it("refuses names a checkout holds and moves a renamed worktree", async () => {
    const { call, refusal } = demo();
    expect(await refusal(call("worktrees", "POST", { body: { name: "main" } }))).toMatchObject({ status: 400 });
    const spike = await call("worktrees", "POST", { body: { name: "spike" } });
    expect(await refusal(call("worktrees", "POST", { body: { name: "spike" } }))).toMatchObject({ status: 409 });
    const renamed = await call("worktree", "PUT", { params: { id: spike.id }, body: { name: "symlinks" } });
    expect(renamed).toMatchObject({ id: spike.id, path: `${ROOT}/.worktrees/symlinks` });
    const registered = await call("worktrees", "POST", { body: { path: "/srv/checkouts/billing" } });
    expect(registered).toMatchObject({ path: "/srv/checkouts/billing", managed: false });
  });

  it("lands a worktree's commits on main", async () => {
    const { call, world } = demo();
    const id = world.worktrees[1]!.id;
    const land = (body: Record<string, unknown>) =>
      call("worktreeLand", "POST", { params: { id }, body: { project: "slopworld", ...body } });
    const dry = await land({ dryRun: true });
    expect(dry.landed).toBe(false);
    expect(dry.commits).toHaveLength(2);
    // main's own changes and SW-42's open checklist stand in the way.
    expect(dry.blockers.map((each: { code: string }) => each.code)).toEqual(["target_dirty", "checklist_open"]);
    world.checkouts.main = checkoutOf(world.log[world.worktrees[0]!.head]!.files);
    const landed = await land({ forceChecklist: true });
    expect(landed.landed).toBe(true);
    expect(world.worktrees.map((each) => each.id)).toEqual(["main"]);
    expect(world.worktrees[0]!.head).toBe("c27f5d3");
    const card = world.findCard("SW-42")!;
    expect(card.column).toBe("done");
    expect(card.card.comments?.at(-1)?.text).toMatch(/^Landed .* on main \(2 commits\)\. Checklist forced\.$/);
    const notes = await call("read", "GET", { query: { path: `${ROOT}/notes/sandbox-isolation.md` } });
    expect(notes.text).toContain("dangling symlink is skipped");
  });
});

describe("demo daemon board", () => {
  it("takes back a whole edit that fails part way", async () => {
    const { board, refusal, world } = demo();
    const before = world.findCard("SW-42")!;
    expect(
      await refusal(board({ action: "move-card", card: "SW-42", column: "done", before: "c-nowhere" })),
    ).toMatchObject({ status: 400 });
    expect(world.findCard("SW-42")!.column).toBe(before.column);
    expect(await refusal(board({ action: "link", card: "SW-42", kind: "card", text: "SW-42" }))).toEqual({
      status: 400,
      message: "a card cannot link to itself",
    });
  });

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

describe("demo flows", () => {
  const runIds = async (call: ReturnType<typeof demo>["call"]) =>
    (await call("flowRuns", "GET")).runs.map((each: { id: string }) => each.id);

  it("removes ended runs and keeps live ones with a reason", async () => {
    const { call, refusal } = demo();
    const reply = await call("flowRunsRemove", "POST", { body: { ids: ["r-9", "r-7", "r-12", "nope"] } });
    expect(reply.removed).toEqual(["r-9", "r-7"]);
    expect(reply.kept).toMatchObject([{ id: "r-12", reason: "is still running" }]);
    const left = await runIds(call);
    expect(left).toContain("r-8");
    expect(left).not.toContain("r-9");
    expect(await refusal(call("flowRunsRemove", "POST"))).toMatchObject({ status: 400 });
    // A link to a removed run says so, and does not open an empty page.
    expect((await call("flowRun", "GET", { params: { id: "r-8" } })).run.id).toBe("r-8");
    expect(await refusal(call("flowRun", "GET", { params: { id: "r-9" } }))).toEqual({
      status: 404,
      message: "No run `r-9`.",
    });
  });

  it("lists at most the 500 runs one Clear may remove, then the rest", async () => {
    const { call, world } = demo();
    const { runs } = world.flows;
    const ended = async () =>
      clearable((await call("flowRuns", "GET")).runs as { id: string; status: string }[]).map(({ id }) => id);
    const clear = async () => call("flowRunsRemove", "POST", { body: { ids: await ended() } });
    await clear();
    const params = { project: "p-slopworld", name: "deliver" };
    const started: string[] = [];
    for (let i = 0; i < 501; i++) {
      const inputsJson = JSON.stringify({ worktree: `w-${i}` });
      started.push((await call("flowStart", "POST", { params, body: { inputsJson } })).id);
      runs.act(started.at(-1)!, { action: "cancel" });
    }
    expect((await clear()).removed).toHaveLength(500);
    expect(await ended()).toEqual([started[0]]);
  });

  it("keeps the version a past run follows when its flow is deleted", async () => {
    const { call, refusal } = demo();
    const live = (await call("flowRuns", "GET", { query: { flow: "deliver", live: "true" } })).runs;
    for (const { id } of live) await call("flowRun", "POST", { params: { id }, body: { action: "cancel" } });
    const params = { project: "p-slopworld", name: "deliver" };
    const saved = await call("flow", "GET", { params });
    await call("flow", "DELETE", { params });
    expect(await refusal(call("flow", "GET", { params }))).toEqual({ status: 404, message: "No flow `deliver`." });
    const { sourceHash } = await call("flowRun", "GET", { params: { id: "r-9" } });
    const pinned = await call("flow", "GET", { params, query: { hash: sourceHash, run: "r-9" } });
    expect(pinned.text).toBe(saved.text);
    expect(pinned.diagram).toEqual(saved.diagram);
    // The version goes with the last run that shows it: a removed run names nothing.
    await call("flowRunsRemove", "POST", { body: { ids: ["r-9"] } });
    expect(await refusal(call("flow", "GET", { params, query: { hash: sourceHash, run: "r-9" } }))).toMatchObject({
      status: 404,
    });
  });

  it("deletes a flow without live runs, and the Deliver scene brings its own back", async () => {
    const { call, refusal, world } = demo();
    const names = async () => (await call("flows", "GET")).flows.map((each: { name: string }) => each.name);
    const remove = (name: string) => call("flow", "DELETE", { params: { project: "p-slopworld", name } });
    const [deliver, tidy] = await names();
    expect(await refusal(remove(deliver))).toMatchObject({ status: 409 });
    await remove(tidy);
    expect(await names()).toEqual([deliver]);
    expect(await refusal(remove(tidy))).toMatchObject({ status: 404 });
    world.flows.deliver.restart();
    expect(await names()).toEqual([deliver, tidy]);
  });
});

describe("demo replay", () => {
  it("puts files, worktrees and agents back", async () => {
    const { call, world, daemon } = demo();
    const initial = world.snapshot();
    const read = await call("read", "GET", { query: { path: `${ROOT}/README.md` } });
    await call("saveText", "PUT", { body: { path: `${ROOT}/README.md`, original: read.text, text: "gone\n" } });
    await call("worktrees", "POST", { body: { name: "spike" } });
    await call("sessionStop", "POST", { params: { name: "release" } }).catch(() => undefined);
    const release = world.configs.find((each) => each.name === "release")!;
    await call("sessionUpdate", "PUT", { params: { name: "release" }, body: { ...release, name: "boss" } });
    expect(daemon.renamedFrom("release")).toBe(true);
    world.restore(initial);
    expect((await call("read", "GET", { query: { path: `${ROOT}/README.md` } })).text).toBe(read.text);
    expect(world.worktrees.map((each) => each.name)).toEqual(["main", "preset-path-check"]);
    expect(world.sessions.some((each) => each.name === "release")).toBe(true);
    expect(daemon.renamedFrom("release")).toBe(false);
  });
});
