import { describe, expect, it, vi } from "vitest";
import { createLaunchCatalog } from "../src/app/services/catalog";
import { FilesService } from "../src/app/services/files";
import { LibraryService } from "../src/app/services/library";
import { type BrowseScope, ProjectsService } from "../src/app/services/projects";
import { Sessions } from "../src/app/services/sessions";
import { Value } from "../src/hub/value";
import type { Project, SessionView } from "../src/protocol/gen/slopworld_pb";
import { fakeHub } from "./fake-hub";
import { deferred, tick } from "./support";

const deny = () => Promise.reject(new Error("denied"));

const repo = { id: "p", name: "repo", dir: "/repo" } as Project;
const tree = (id: string, extra: object = {}) => ({
  id,
  name: id,
  projectId: "p",
  path: id === "main" ? "/repo" : `/trees/${id}`,
  phase: "ready",
  branch: "b",
  ...extra,
});

/** The catalog with checkouts, as the push and `GET projects?checkouts=true` carry it. */
const catalog = (projects: Project[], worktrees: object[] = [tree("main")]) => ({
  projects,
  checkouts: projects.map(({ name }) => ({ project: name, worktrees })),
});

async function projectsSetup(replies: Parameters<typeof fakeHub>[0] = {}) {
  const fake = fakeHub({
    "GET projects": ({ query }) => {
      expect(query).toEqual({ checkouts: true });
      return catalog([repo]);
    },
    ...replies,
  });
  const layers = new Value<{ device: Record<string, unknown>; shared: Record<string, unknown> }>({
    device: {},
    shared: {},
  });
  const projects = new ProjectsService(fake.hub, {
    layers,
    set: (layer, key, value) => {
      const now = layers.get();
      layers.set({ ...now, [layer]: { ...now[layer], [key]: value } });
    },
  });
  await tick();
  return { ...fake, projects };
}

describe("project mutations", () => {
  it("creates or updates by the saved name, then reads the catalog again", async () => {
    const { projects, routes, last } = await projectsSetup();
    await projects.save(undefined, { name: "new" });
    expect(last("POST projects")).toEqual({ body: { name: "new" } });
    await projects.save(repo, { name: "renamed" });
    expect(last("PUT project")).toEqual({ params: { name: "repo" }, body: { name: "renamed" } });
    await projects.remove(repo);
    expect(last("DELETE project")).toEqual({ params: { name: "repo" } });
    expect(routes().filter((route) => route === "GET projects")).toHaveLength(4);
  });

  it("refuses a project renamed or removed elsewhere", async () => {
    const { projects, routes } = await projectsSetup();
    await expect(projects.save({ ...repo, name: "old" } as Project, {})).rejects.toThrow("project changed");
    await expect(projects.remove({ ...repo, id: "gone" } as Project)).rejects.toThrow("project changed");
    expect(routes()).not.toContain("DELETE project");
  });

  it("reads the catalog after a refused change too, and reports the refusal", async () => {
    const { projects, routes } = await projectsSetup({ "DELETE worktree": deny });
    await expect(projects.removeWorktree("repo", "w")).rejects.toThrow("denied");
    expect(routes().slice(-2)).toEqual(["DELETE worktree", "GET projects"]);
  });

  it("shows the project of a new worktree through the filter, not of an edited one", async () => {
    const { projects, last } = await projectsSetup({ "POST worktrees": () => tree("w") });
    projects.setProjectFilter([]);
    await projects.saveWorktree({ project: "repo", name: "w" }, "id");
    expect(last("PUT worktree")).toMatchObject({ params: { id: "id" }, query: { project: "repo" } });
    expect(projects.projectFilter.get()).toEqual([]);
    expect(await projects.saveWorktree({ project: "repo", name: "w" })).toMatchObject({ id: "w" });
    expect(projects.projectFilter.get()).toEqual(["p"]);
  });

  it("lands without a catalog read on a dry run and with one after a land", async () => {
    const { projects, routes, last } = await projectsSetup({ "POST worktreeLand": () => ({ target: "main" }) });
    const reads = () => routes().filter((route) => route === "GET projects").length;
    const before = reads();
    const plan = await projects.land("repo", "w 1", { dryRun: true, stopSessions: true });
    expect(plan.target).toBe("main");
    expect(last("POST worktreeLand")).toEqual({
      params: { id: "w 1" },
      body: { project: "repo", dryRun: true, stopSessions: true },
    });
    expect(reads()).toBe(before);
    await projects.land("repo", "w 1", { dryRun: false });
    expect(reads()).toBe(before + 1);
  });

  it("does not claim success across a reconnect, and refuses offline", async () => {
    const fake = await projectsSetup({
      "POST projectPreview": () => {
        fake.reconnect();
        return { dir: "/tmp/x" };
      },
      "POST projects": () => fake.reconnect(),
    });
    await expect(fake.projects.preview("x")).rejects.toThrow("connection changed");
    await expect(fake.projects.save(undefined, {})).rejects.toThrow("connection changed");
    fake.disconnect();
    await expect(fake.projects.save(undefined, {})).rejects.toThrow("Waiting");
  });
});

describe("checkouts", () => {
  it("offers only ready checkouts of the project at absolute paths", async () => {
    const { projects } = await projectsSetup({
      "GET projects": () =>
        catalog(
          [repo],
          [
            tree("main"),
            tree("topic"),
            tree("busy", { phase: "allocating" }),
            tree("relative", { path: "x" }),
            tree("foreign", { projectId: "q" }),
          ],
        ),
    });
    expect(projects.scopes.get().map(({ label, name }) => [label, name])).toEqual([
      ["repo", "Main checkout"],
      ["repo / topic", "topic"],
    ]);
  });

  it("a checkout that moved is not the one a pane was opened on", async () => {
    const { projects, reconnect } = await projectsSetup();
    const scope = projects.scopes.get()[0]!;
    expect(projects.current({ ...scope })).toBe(scope);
    expect(() => projects.current({ ...scope, root: "/elsewhere" })).toThrow("moved");
    reconnect();
    expect(() => projects.current(scope)).toThrow("Waiting");
  });

  it("a storage folder resolves only while Files shows it", async () => {
    const { projects } = await projectsSetup();
    projects.focusStorage("/a", "");
    const a = projects.knownScopes.get().at(-1)!;
    expect(a).toMatchObject({ label: "/a", root: "/a", project: "" });
    expect(projects.current(a)).toBe(a);
    projects.focusStorage("/b", "B");
    expect(() => projects.current(a)).toThrow("no longer shown");
    projects.storageFocus.set(null);
    expect(projects.knownScopes.get()).toBe(projects.scopes.get());
  });

  it.each<[string, object[], Project[], readonly string[] | null]>([
    ["No projects are available.", [], [], null],
    ["No projects match the sidebar filter.", [], [repo], []],
    ["Loading checkouts…", [tree("w", { phase: "allocating" })], [repo], null],
    ["No project has a directory yet.", [], [{ ...repo, dir: "" } as Project], null],
    ["No ready checkouts are available.", [tree("w", { phase: "broken" })], [repo], null],
  ])("says why there are none: %s", async (message, worktrees, list, filter) => {
    const { projects } = await projectsSetup({ "GET projects": () => catalog(list, worktrees) });
    projects.setProjectFilter(filter);
    expect(projects.emptyReason()).toBe(message);
  });

  it("names the connection first when there is none", async () => {
    const { projects, state } = await projectsSetup();
    state.status.set({ kind: "offline" });
    expect(projects.emptyReason()).toBe("daemon offline");
  });
});

const scope = { key: "k", root: "/repo", project: "repo", projectId: "p", worktree: "w" } as BrowseScope;
const loose = { ...scope, project: "", worktree: "" } as BrowseScope;

function filesSetup(replies: Parameters<typeof fakeHub>[0] = {}) {
  const fake = fakeHub({ "POST run": () => ({ ok: true, session: "term" }), ...replies });
  const projects = {
    scopes: new Value([]),
    acceptedGeneration: new Value(0),
    hasCurrentCatalog: () => true,
    current: (value: BrowseScope) => value,
  } as unknown as ProjectsService;
  return { ...fake, files: new FilesService(fake.hub, projects) };
}

describe("file operations", () => {
  it("never sends a path that leaves the checkout", async () => {
    const { files, calls } = filesSetup();
    for (const path of ["../x", "a/../../x", "/etc", "a//b", "a/", "a\0b", "."]) {
      const target = { scope, path };
      expect(files.hostPath(target)).toBeUndefined();
      await expect(files.text(target)).rejects.toThrow("Invalid checkout path");
      await expect(files.mutate(target, "DELETE")).rejects.toThrow("Invalid checkout path");
      await expect(files.saveText(target, "", "")).rejects.toThrow("Invalid checkout path");
    }
    expect(calls).toEqual([]);
  });

  it("never renames or deletes the checkout itself", async () => {
    const { files, calls } = filesSetup();
    await expect(files.mutate({ scope, path: "" }, "DELETE")).rejects.toThrow("inside the checkout");
    await expect(files.mutate({ scope, path: "" }, "PUT", "x")).rejects.toThrow("inside the checkout");
    expect(calls).toEqual([]);
  });

  it("creates and renames to single names only", async () => {
    const { files, last, calls } = filesSetup();
    for (const name of [undefined, "", ".", "..", "a/b", "a\0"])
      await expect(files.mutate({ scope, path: "a" }, "POST", name)).rejects.toThrow("single file");
    expect(calls).toEqual([]);
    await files.mutate({ scope, path: "" }, "POST", "..name", "folder");
    expect(last("POST files")).toEqual({ body: { path: "/repo", name: "..name", kind: "folder" } });
  });

  it("reads within the checkout's root", async () => {
    const { files, last } = filesSetup({
      "GET read": () => ({ text: "t", truncated: true, extra: 1 }),
      "GET fileStat": () => ({ isFile: true, stamp: "s", extra: 1 }),
      "GET image": () => ({ data: new Uint8Array([1]) }),
    });
    const target = { scope, path: "a/b" };
    expect(await files.text(target)).toEqual({ text: "t", truncated: true });
    expect(await files.stat(target)).toEqual({ isFile: true, stamp: "s" });
    expect(await files.image(target)).toEqual(new Uint8Array([1]));
    for (const route of ["read", "fileStat", "image"])
      expect(last(`GET ${route}`)).toEqual({ query: { path: "/repo/a/b", root: "/repo" } });
  });

  it("sends the text an edit started from, and reports a reconnect as unknown", async () => {
    const fake = filesSetup({ "PUT saveText": () => fake.reconnect() });
    await expect(fake.files.saveText({ scope, path: "a" }, "old", "new")).rejects.toThrow("connection changed");
    expect(fake.last("PUT saveText")).toEqual({
      body: { path: "/repo/a", root: "/repo", original: "old", text: "new" },
    });
  });

  it("runs a project's actions in its scope, and loose ones on the host", async () => {
    const { files, last } = filesSetup({ "POST fileAction": () => ({ ok: true, output: "out" }) });
    expect(await files.runAction({ scope, path: "a" }, "make")).toBe("out");
    expect(last("POST fileAction")).toMatchObject({ body: { project: "repo", worktree: "w", host: false } });
    await files.runAction({ scope: loose, path: "a" }, "make");
    expect(last("POST fileAction")).toMatchObject({ body: { host: true } });
    expect(await files.actionTerminal({ scope, path: "d/a" }, "make")).toBe("term");
    expect(last("POST run")).toMatchObject({ body: { host: false, temp: false, hold: true, label: "fa-a" } });
    await files.actionTerminal({ scope: loose, path: "a" }, "make");
    expect(last("POST run")).toMatchObject({ body: { host: true, temp: true } });
  });

  it("reports an action that failed or never started", async () => {
    const { files } = filesSetup({
      "POST fileAction": () => ({ ok: false, output: "exit 2" }),
      "POST run": () => ({ ok: true, session: "" }),
    });
    const target = { scope, path: "a" };
    await expect(files.runAction(target, "  ")).rejects.toThrow("no command");
    await expect(files.runAction(target, "make")).rejects.toThrow("exit 2");
    await expect(files.actionTerminal(target, "make")).rejects.toThrow("did not start");
    await expect(files.terminal(target, true)).rejects.toThrow("did not start");
  });

  it("opens a shell in the folder, quoting its name for both shells", async () => {
    const { files, last } = filesSetup();
    await files.terminal({ scope, path: "it's/f.txt" }, false);
    const { body } = last("POST run") as { body: { path: string; command: string; host: boolean } };
    expect(body).toMatchObject({ host: true, path: "/repo/it's", label: "shell-it's" });
    // Undo one level of quoting: what bash -lc receives.
    const script = body.command.slice("bash -lc '".length, -1).replaceAll("'\\''", "'");
    // biome-ignore lint/suspicious/noTemplateCurlyInString: shell syntax
    expect(script).toBe("cd -- '/repo/it'\\''s' && exec \"${SHELL:-bash}\"");
    await files.terminal({ scope, path: "d" }, true);
    expect(last("POST run")).toMatchObject({ body: { path: "/repo/d" } });
  });
});

describe("launch catalog", () => {
  it("builds a preset from the daemon's current list, and not from a failed read", async () => {
    let list: () => unknown = () => ({ revision: "new" });
    const { hub, last, routes } = fakeHub({ "GET presets": () => list() });
    const catalog = createLaunchCatalog(hub);
    const definition = vi.fn(() => ({ kind: { case: undefined } }) as never);
    await catalog.savePreset("app_presets", "a", definition);
    expect(definition).toHaveBeenCalledWith({ revision: "new" });
    expect(last("PUT preset")).toMatchObject({ params: { kind: "app_presets", name: "a" } });

    list = deny;
    await tick();
    await expect(catalog.savePreset("app_presets", "a", definition)).rejects.toThrow("denied");
    expect(routes().filter((route) => route === "PUT preset")).toHaveLength(1);
  });

  it("reloads the list after a refused change", async () => {
    const { hub, routes } = fakeHub({ "DELETE preset": deny, "POST profiles": deny, "DELETE template": deny });
    const catalog = createLaunchCatalog(hub);
    await expect(catalog.removePreset("sandbox_presets", "a")).rejects.toThrow("denied");
    expect(routes().at(-1)).toBe("GET presets");
    await expect(catalog.createProfile("claude", "work", true)).rejects.toThrow("denied");
    expect(routes().at(-1)).toBe("GET profiles");
    await expect(catalog.removeTemplate({ name: "t", version: 3n })).rejects.toThrow("denied");
    expect(routes().at(-1)).toBe("GET templates");
  });

  it("deletes a template at the version listed", async () => {
    const { hub, last } = fakeHub();
    await createLaunchCatalog(hub).removeTemplate({ name: "t", version: 2n ** 60n });
    expect(last("DELETE template")).toEqual({ params: { name: "t" }, query: { version: String(2n ** 60n) } });
  });

  it("creates a template without a previous name and replaces it with one", async () => {
    const { hub, last, routes } = fakeHub();
    const catalog = createLaunchCatalog(hub);
    await catalog.saveTemplate({ name: "new" });
    expect(last("POST templates")).toMatchObject({ body: { name: "new" } });
    await catalog.saveTemplate({ name: "renamed" }, "new");
    expect(last("PUT template")).toMatchObject({ params: { name: "new" }, body: { name: "renamed" } });
    await catalog.captureTemplate("agent", "copy");
    expect(last("POST templates")).toEqual({ body: { source: "agent", name: "copy" } });
    // The first load and the first save's reload share one read.
    expect(routes().filter((route) => route === "GET templates")).toHaveLength(3);
  });

  it("does not claim success across a reconnect or offline", async () => {
    const fake = fakeHub({ "POST presetCopy": () => fake.reconnect() });
    const catalog = createLaunchCatalog(fake.hub);
    await expect(catalog.copyPreset("app_presets", "a", "b")).rejects.toThrow("Connection changed");
    fake.disconnect();
    await expect(catalog.importProfile("claude", "x")).rejects.toThrow("Not connected");
    expect(fake.routes()).not.toContain("POST profileImport");
  });
});

describe("library", () => {
  it("saves one change at a time", async () => {
    let release!: () => void;
    const { hub, last } = fakeHub({ "POST library": () => new Promise<void>((resolve) => (release = resolve)) });
    const library = new LibraryService(hub);
    const saving = library.save({ name: "a" });
    expect(library.busy.get()).toBe(true);
    await expect(library.remove("b")).rejects.toThrow("already being saved");
    release();
    await saving;
    expect(library.busy.get()).toBe(false);
    expect(last("POST library")).toEqual({ body: { name: "a" } });
    await library.save({ name: "b" }, "a");
    expect(last("PUT libraryItem")).toMatchObject({ params: { name: "a" }, body: { name: "b" } });
  });

  it("saves an edit opened before a reconnect on the connection current at the write", async () => {
    const fake = fakeHub();
    const library = new LibraryService(fake.hub);
    fake.reconnect();
    await library.save({ name: "b" }, "a");
    expect(fake.last("PUT libraryItem")).toMatchObject({ params: { name: "a" }, body: { name: "b" } });
  });

  it("is free again after a refusal, with the list read", async () => {
    const { hub, routes } = fakeHub({ "DELETE libraryItem": deny });
    const library = new LibraryService(hub);
    await expect(library.remove("a")).rejects.toThrow("denied");
    expect(library.busy.get()).toBe(false);
    expect(routes()).toEqual(["DELETE libraryItem", "GET library"]);
  });

  it("reports a reconnect during any operation as unknown", async () => {
    const reconnect = () => fake.reconnect();
    const fake = fakeHub({
      "POST libraryItemRun": reconnect,
    });
    const library = new LibraryService(fake.hub);
    await expect(library.run("a", {})).rejects.toThrow("Connection changed");
    expect(library.busy.get()).toBe(false);
  });

  it("says when a prompt could not be sent", () => {
    const { hub, state } = fakeHub();
    const library = new LibraryService(hub);
    library.pastePrompt("prompt", "agent");
    expect(state.send).toHaveBeenCalledWith({ case: "pastePrompt", value: { name: "agent", prompt: "prompt" } });
    state.send.mockReturnValue(false);
    expect(() => library.pastePrompt("prompt", "agent")).toThrow("Connect");
  });

  it("reads while watched and never polls", async () => {
    vi.useFakeTimers();
    try {
      const { hub, routes } = fakeHub({ "GET library": () => ({ library: [{ kind: "prompt" }] }) });
      const library = new LibraryService(hub);
      const first = library.watch();
      const second = library.watch();
      await vi.advanceTimersByTimeAsync(30_000);
      expect(routes()).toHaveLength(1);
      first();
      first();
      second();
      await vi.advanceTimersByTimeAsync(20_000);
      expect(routes()).toHaveLength(1);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("session changes", () => {
  const session = (extra: object = {}) =>
    ({
      name: "a",
      project: "repo",
      launch: { stateId: "s" },
      runtime: { alive: true, runId: 1n },
      ...extra,
    }) as SessionView;

  function setup(replies: Parameters<typeof fakeHub>[0] = {}) {
    const fake = fakeHub(replies);
    fake.state.sessions.set([session()]);
    return { ...fake, sessions: new Sessions(fake.hub) };
  }

  it("applies each change by name, then reads the catalog", async () => {
    const { sessions, routes, last, state } = setup();
    await sessions.label(session(), "L");
    expect(last("PUT sessionLabel")).toEqual({ params: { name: "a" }, body: { label: "L" } });
    await sessions.resetState(session());
    await sessions.savePermissions(session(), {});
    await sessions.remove(session());
    expect(routes()).toEqual(["PUT sessionLabel", "POST sessionStateReset", "PUT agentPermissions", "DELETE session"]);
    expect(state.refreshSessions).toHaveBeenCalledTimes(4);
  });

  it("refuses an agent recreated under the same name, before sending anything", async () => {
    const { sessions, calls } = setup();
    const recreated = session({ launch: { stateId: "other" } });
    await expect(sessions.remove(recreated)).rejects.toThrow("has changed");
    await expect(sessions.resetState(recreated)).rejects.toThrow("has changed");
    await expect(sessions.agentShell(recreated)).rejects.toThrow("has changed");
    await expect(sessions.remove(session({ name: "gone" }))).rejects.toThrow("has changed");
    expect(calls).toEqual([]);
  });

  it("runs changes to one session in the order asked, past a failure", async () => {
    const { sessions, routes } = setup({ "DELETE session": deny });
    const removing = sessions.remove(session());
    const labelling = sessions.label(session(), "x");
    const other = sessions.label(session({ name: "a" }), "y");
    expect(sessions.busy("a")).toBe(true);
    await expect(removing).rejects.toThrow("denied");
    await Promise.all([labelling, other]);
    expect(routes()).toEqual(["DELETE session", "PUT sessionLabel", "PUT sessionLabel"]);
    expect(sessions.busy("a")).toBe(false);
  });

  it("drops a waiting change when the connection it was asked on is gone", async () => {
    const { sessions, calls, hub } = setup({ "DELETE session": deny });
    const removing = sessions.remove(session());
    const labelling = sessions.label(session(), "x");
    (hub as { generation: number }).generation++;
    await expect(removing).rejects.toThrow();
    await expect(labelling).rejects.toThrow("onnection");
    expect(calls).toHaveLength(1);
  });

  it("stops the run that a restart ahead of it started", async () => {
    const reply = deferred<object>();
    const { sessions, state, routes } = setup({ "POST sessionRestart": () => reply.promise });
    const restarting = sessions.action(session(), "restart");
    const stopping = sessions.action(session(), "stop");
    state.sessions.set([session({ runtime: { alive: true, runId: 2n } })]);
    reply.resolve({});
    await Promise.all([restarting, stopping]);
    expect(routes()).toEqual(["POST sessionRestart", "POST sessionStop"]);
    // Asked for on a run that is already gone, with nothing ahead of it.
    await expect(sessions.action(session(), "stop")).rejects.toThrow("has changed");
  });

  it("does not act on an agent recreated while the action waited", async () => {
    const reply = deferred<object>();
    const { sessions, state, routes } = setup({ "POST sessionRestart": () => reply.promise });
    const restarting = sessions.action(session(), "restart");
    const stopping = sessions.action(session(), "stop");
    state.sessions.set([session({ launch: { stateId: "other" } })]);
    reply.resolve({});
    await restarting;
    await expect(stopping).rejects.toThrow("has changed");
    expect(routes()).toEqual(["POST sessionRestart"]);
  });

  it("a waiting change gives up when the connection changes under a stuck call", async () => {
    const { sessions, state, calls, reconnect } = setup({ "DELETE session": () => new Promise<object>(() => {}) });
    void sessions.remove(session());
    const labelling = sessions.label(session(), "x");
    reconnect();
    state.status.set({ kind: "connected" });
    await expect(labelling).rejects.toThrow("onnection");
    expect(calls).toHaveLength(1);
  });

  it("a waiting change gives up after a while, and later ones keep their place", async () => {
    const reply = deferred<object>();
    const { sessions, state, routes } = setup({ "DELETE session": () => reply.promise });
    const timers: (() => void)[] = [];
    state.clock.setTimeout = ((run: () => void) => timers.push(run)) as never;
    const removing = sessions.remove(session());
    const labelling = sessions.label(session(), "x");
    timers[0]!();
    await expect(labelling).rejects.toThrow("still running");
    const resetting = sessions.resetState(session());
    await tick();
    expect(routes()).toEqual(["DELETE session"]);
    reply.resolve({});
    await Promise.all([removing, resetting]);
    expect(routes()).toEqual(["DELETE session", "POST sessionStateReset"]);
    expect(sessions.busy("a")).toBe(false);
  });

  it("a resume waits for a run other than the one it replaces", async () => {
    const { sessions, state } = setup();
    const done = vi.fn();
    const resumed = sessions.action(session(), "resume").then(done);
    await tick();
    state.sessions.set([session()]);
    await tick();
    expect(done).not.toHaveBeenCalled();
    state.sessions.set([session({ runtime: { alive: true, runId: 2n } })]);
    await resumed;
    expect(done).toHaveBeenCalledWith(expect.objectContaining({ runtime: { alive: true, runId: 2n } }));
  });

  it("waits for a host shell, and for a sandboxed one beside an agent", async () => {
    const { sessions, state, last } = setup({ "POST run": () => ({ session: "sh" }) });
    const open = vi.fn();
    const shell = (host: boolean) => [session(), session({ name: "sh", host })];
    const hosted = sessions.shell("repo", "main").then(open);
    await tick();
    state.sessions.set(shell(false));
    await tick();
    expect(open).not.toHaveBeenCalled();
    state.sessions.set(shell(true));
    await hosted;
    expect(last("POST run")).toEqual({ body: { kind: "shell", host: true, project: "repo", worktree: "main" } });

    const beside = sessions.agentShell(session()).then(open);
    await tick();
    expect(open).toHaveBeenCalledOnce();
    state.sessions.set(shell(false));
    await beside;
    expect(last("POST run")).toEqual({ body: { kind: "shell", project: "repo", like: "a" } });
  });

  it("does not load a draft for a record that changed meanwhile", async () => {
    const saved = [{ name: "a", stateId: "s", autostart: true }];
    const { sessions, state } = setup({ "GET config": () => ({ values: { session: saved } }) });
    expect(await sessions.loadDraft(session())).toEqual(saved[0]);
    saved[0]!.stateId = "other";
    await expect(sessions.loadDraft(session())).rejects.toThrow("no longer available");
    state.sessions.set([]);
    await expect(sessions.loadDraft(session())).rejects.toThrow("changed while");
  });
});
