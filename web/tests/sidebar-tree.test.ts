import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { type SessionView, SessionViewSchema } from "../src/protocol/gen/slopworld_pb";
import { Navigation } from "../src/sidebar/tree/model";
import { type FlatRow, flatten, sessionOrder, type TreeNode } from "../src/sidebar/tree/nodes";
import { agentTree, compareNames, openViewNodes } from "../src/sidebar/tree/policy";
import { group, groups, type LayoutNode, pane, splitBeside } from "../src/workspace/layout";

type Init = {
  name: string;
  project?: string;
  host?: boolean;
  ephemeral?: boolean;
  cmd?: string;
  agent?: string;
  parent?: string;
  worker?: boolean;
  state?: "working" | "idle" | "down";
};

function session(init: Init): SessionView {
  const alive = init.state !== undefined && init.state !== "down";
  return create(SessionViewSchema, {
    name: init.name,
    project: init.project ?? "",
    host: init.host ?? false,
    ephemeral: init.ephemeral ?? false,
    launch: { agent: init.host || init.worker ? "" : (init.agent ?? "claude"), cmd: init.cmd },
    runtime: { alive, state: alive ? init.state : "" },
    worker: init.worker ? { enabled: true, parent: init.parent ?? "" } : undefined,
  });
}

/** Compact picture of visible rows: "#project", "name", nested names indented. */
function picture(rows: readonly FlatRow[]): string[] {
  return rows.map(({ node, depth }) =>
    node.kind === "project"
      ? `#${node.project || "no project"} ${node.active}/${node.total}`
      : node.kind === "section"
        ? `[${node.label}]`
        : `${"  ".repeat(depth)}${node.kind === "session" ? node.name : node.id}`,
  );
}

const tree = (sessions: SessionView[], projects: string[] = [], visible?: (s: SessionView) => boolean) =>
  agentTree({ sessions, projects, visible });

describe("sidebar tree policy", () => {
  it("puts project-less sessions on top and projects A to Z with counts", () => {
    const roots = tree(
      [
        session({ name: "b-agent", project: "beta", state: "working" }),
        session({ name: "loose" }),
        session({ name: "a-agent", project: "alpha", state: "idle" }),
        session({ name: "a-two", project: "alpha", state: "working" }),
      ],
      ["gamma"],
    );
    expect(picture(flatten(roots, new Set()))).toEqual([
      "loose",
      "#alpha 1/2",
      "a-agent",
      "a-two",
      "#beta 1/1",
      "b-agent",
      "#gamma 0/0",
    ]);
  });

  it("orders shells and errands before agents, agents by natural name", () => {
    const roots = tree([
      session({ name: "agent10", project: "p" }),
      session({ name: "agent9", project: "p" }),
      session({ name: "zsh", project: "p", host: true }),
      session({ name: "build", project: "p", ephemeral: true, host: true, cmd: "make" }),
    ]);
    expect(picture(flatten(roots, new Set()))).toEqual(["#p 0/2", "build", "zsh", "agent9", "agent10"]);
  });

  it("nests workers under a shown parent and sends orphans to their project", () => {
    const roots = tree([
      session({ name: "lead", project: "p" }),
      session({ name: "w1", project: "p", worker: true, parent: "lead" }),
      session({ name: "w2", project: "p", worker: true, parent: "gone" }),
      session({ name: "w3", project: "p", worker: true, parent: "w1" }),
      session({ name: "w4", worker: true, parent: "missing" }),
    ]);
    expect(picture(flatten(roots, new Set()))).toEqual(["#p 0/1", "w2", "w3", "lead", "  w1", "#no project 0/0", "w4"]);
  });

  it("nests workers a flow run spawned under the run, first in their project", () => {
    const roots = tree([
      session({ name: "lead", project: "p" }),
      session({ name: "review", project: "p", worker: true, parent: "flow:deliver#r-12" }),
      session({ name: "fixer", project: "p", worker: true, parent: "flow:deliver#r-12" }),
      session({ name: "w1", project: "p", worker: true, parent: "lead" }),
      session({ name: "odd", project: "p", worker: true, parent: "flow:no-run" }),
    ]);
    expect(picture(flatten(roots, new Set()))).toEqual([
      "#p 0/1",
      "run:flow:deliver#r-12",
      "  fixer",
      "  review",
      "odd",
      "lead",
      "  w1",
    ]);
    const run = roots.find((node) => node.kind === "project")?.children[0];
    expect(run).toMatchObject({ kind: "run", flow: "deliver", run: "r-12" });
  });

  it("un-nests workers whose parent is filtered out but keeps header counts", () => {
    const roots = tree(
      [
        session({ name: "lead", project: "p", state: "down" }),
        session({ name: "w1", project: "p", worker: true, parent: "lead", state: "working" }),
      ],
      [],
      (s) => s.worker?.enabled === true || s.runtime?.alive === true,
    );
    expect(picture(flatten(roots, new Set()))).toEqual(["#p 0/1", "w1"]);
  });

  it("folds by node id and keeps fold state across regrouping", () => {
    const sessions = [
      session({ name: "a", project: "p" }),
      session({ name: "w", project: "p", worker: true, parent: "a" }),
    ];
    const folded = new Set(["project:p"]);
    expect(picture(flatten(tree(sessions), folded))).toEqual(["#p 0/1"]);
    expect(flatten(tree(sessions), folded)[0]!.folded).toBe(true);
    const nested = new Set(["session:a"]);
    expect(picture(flatten(tree(sessions), nested))).toEqual(["#p 0/1", "a"]);
    // A new session elsewhere does not disturb the fold.
    const more = [...sessions, session({ name: "b", project: "q" })];
    expect(picture(flatten(tree(more), folded))).toEqual(["#p 0/1", "#q 0/1", "b"]);
  });

  it("gives position shortcuts visible sessions in tree order", () => {
    const roots: TreeNode[] = tree([
      session({ name: "shell", host: true }),
      session({ name: "x", project: "p" }),
      session({ name: "y", project: "q" }),
    ]);
    expect(sessionOrder(flatten(roots, new Set()))).toEqual(["shell", "x", "y"]);
    expect(sessionOrder(flatten(roots, new Set(["project:p"])))).toEqual(["shell", "y"]);
  });

  it("compares names naturally", () => {
    expect(["a10", "a2", "B1", "a02x"].sort(compareNames)).toEqual(["a2", "a02x", "a10", "B1"]);
  });
});

describe("open views", () => {
  it("lists file readers and code panes in pane order with collections and pins", () => {
    const reader = pane("reader", { scope: "s", path: "a.ts", source: "files", pinned: "1" });
    const search = pane("reader", { scope: "s", path: "b.ts", source: "search" });
    const diff = pane("code", { source: "files", intent: "diff", scope: "s", path: "a.ts" });
    const terminal = pane("terminal", { session: "x" });
    let layout: LayoutNode = group([terminal, reader]);
    layout = splitBeside(layout, terminal.id, search, "right");
    layout = splitBeside(layout, search.id, diff, "down");
    const nodes = openViewNodes(layout);
    expect(nodes.map(({ paneId, collection, pinned }) => [paneId, collection, pinned])).toEqual([
      [reader.id, "files", true],
      [search.id, "search", false],
      [diff.id, "files", false],
    ]);
  });
});

describe("agent list sections", () => {
  const list = (input: Partial<Parameters<typeof agentTree>[0]>) =>
    agentTree({
      sessions: [
        session({ name: "ask", project: "p", state: "idle" }),
        session({ name: "busy", project: "p", state: "working" }),
        session({ name: "old", project: "p", state: "down" }),
        session({ name: "lead", project: "p", state: "down" }),
        session({ name: "w1", project: "p", worker: true, parent: "lead", state: "working" }),
      ],
      projects: ["empty"],
      ...input,
    });

  it("lists the agents that need the user on top, and in their project", () => {
    const rows = flatten(list({ needsYou: new Set(["ask", "gone"]) }), new Set());
    expect(picture(rows)).toEqual(["[Needs you]", "ask", "#empty 0/0", "#p 1/4", "ask", "busy", "lead", "  w1", "old"]);
    // Two rows of one session keep their own ids; stepping meets the session once.
    expect(new Set(rows.map(({ node }) => node.id)).size).toBe(rows.length);
    expect(sessionOrder(rows)).toEqual(["ask", "busy", "lead", "w1", "old"]);
  });

  it("folds a project's stopped agents until opened, but not one with workers", () => {
    const roots = list({ foldStopped: { except: new Set() } });
    expect(picture(flatten(roots, new Set()))).toEqual([
      "#empty 0/0",
      "#p 1/4",
      "ask",
      "busy",
      "lead",
      "  w1",
      "[Stopped]",
    ]);
    expect(picture(flatten(roots, new Set(["stopped:p"]))).at(-1)).toBe("old");
    // One open in a pane keeps its row.
    expect(picture(flatten(list({ foldStopped: { except: new Set(["old"]) } }), new Set())).at(-1)).toBe("old");
  });

  it("leaves out projects without a match while filtering", () => {
    const roots = list({ hideEmpty: true, visible: ({ name }) => name === "old" });
    expect(picture(flatten(roots, new Set()))).toEqual(["#p 1/4", "old"]);
  });
});

describe("navigation", () => {
  it("cycles inside a group and resumes at the remembered target outside it", () => {
    const navigation = new Navigation();
    const order = ["a", "b", "c"];
    expect(navigation.select(order, "c", 1, false)).toBe("a");
    expect(navigation.select(order, "a", -1, false)).toBe("c");
    expect(navigation.select(order, undefined, 1, false)).toBe("a");
    expect(navigation.select(order, undefined, -1, false)).toBe("c");
    navigation.remember("b", false);
    navigation.remember("file-1", true);
    expect(navigation.select(order, "elsewhere", 1, false)).toBe("b");
    expect(navigation.select(["file-1", "file-2"], undefined, -1, true)).toBe("file-1");
    expect(navigation.select(["a"], undefined, 1, true)).toBe("a");
    expect(navigation.select([], undefined, 1, false)).toBeUndefined();
  });
});

describe("preview slots", () => {
  it("shows another session in a pager's pane without keeping the pager's reader props", async () => {
    const { Workspace } = await import("../src/workspace/workspace");
    const workspace = new Workspace(() => true);
    const pane = workspace.open("terminal", {
      session: "pager-1",
      reader: "files",
      intent: "view",
      path: "a.ts",
      scope: "s",
    });
    workspace.show("terminal", { session: "agent-1" });
    const { findPane } = await import("../src/workspace/layout");
    // Merged props would leave the agent's pane marked as a reader the watcher stops.
    expect(findPane(workspace.layout.get()!, pane)!.pane.props).toEqual({ session: "agent-1" });
  });

  it("replaces the unpinned preview per collection and keeps pinned panes", async () => {
    const { Workspace } = await import("../src/workspace/workspace");
    const { openFileView, pinFileView } = await import("../src/views/readers/targets");
    const workspace = new Workspace(() => true);
    const app = { workspace } as unknown as Parameters<typeof openFileView>[0];
    const read = (path: string, source = "files") =>
      openFileView(app, "reader", { scope: "s", path, line: "", source }, ["scope", "path", "source"]);
    const files = () =>
      openViewNodes(workspace.layout.get()).map(
        ({ props, pinned, collection }) => `${collection}:${props.path ?? props.file}${pinned ? "!" : ""}`,
      );

    const first = read("a.ts");
    expect(read("b.ts")).toBe(first);
    expect(files()).toEqual(["files:b.ts"]);

    // A diff shares the Files collection and takes over the same slot.
    openFileView(app, "code", { source: "files", intent: "diff", scope: "s", path: "c.ts", patch: "{}" }, [
      "scope",
      "patch",
    ]);
    expect(files()).toEqual(["files:c.ts"]);
    expect(workspace.focusedPane()?.view).toBe("code");

    // Search keeps its own preview.
    read("d.ts", "search");
    expect(files()).toEqual(["files:c.ts", "search:d.ts"]);

    pinFileView(app, first);
    read("e.ts");
    expect(files()).toEqual(["files:c.ts!", "search:d.ts", "files:e.ts"]);

    // Reopening an open file focuses it instead of replacing the preview.
    read("e.ts");
    const pinned = openFileView(
      app,
      "reader",
      { scope: "s", path: "f.ts", line: "", source: "files" },
      ["scope", "path", "source"],
      true,
    );
    expect(files()).toEqual(["files:c.ts!", "search:d.ts", "files:e.ts", "files:f.ts!"]);
    expect(workspace.focused.get()).toBe(pinned);
  });
});

describe("view history restore", () => {
  async function setup() {
    const { Workspace } = await import("../src/workspace/workspace");
    const { SidebarModel } = await import("../src/sidebar/tree/model");
    const { Value } = await import("../src/hub/value");
    const workspace = new Workspace(() => true);
    const sessions = new Value<readonly SessionView[]>([]);
    const listedTitles = new Value<ReadonlyMap<string, string>>(new Map());
    const services = {
      sessions: {
        hub: { sessions, listedTitles },
        list: () => sessions.get(),
        find: (name: string) => (name ? session({ name }) : undefined),
      },
      projects: {
        catalog: { value: new Value(null) },
        projectFilter: new Value(null),
        projectVisibility: () => () => true,
      },
      notifications: { pending: new Value([]) },
      inbox: { inbox: { value: new Value(null) } },
      preferences: { layers: new Value({ shared: {}, device: {} }), set: () => {} },
    } as unknown as ConstructorParameters<typeof SidebarModel>[0];
    return { workspace, sessions, listedTitles, model: new SidebarModel(services, workspace) };
  }
  const reader = (path: string) => ({ scope: "s", path, line: "", source: "files", pinned: "1" });

  it("publishes the agents tree again when the sessions or the filter change", async () => {
    const { sessions, listedTitles, model } = await setup();
    const names = () => model.agentRows().map(({ node }) => node.id);
    expect(names()).toEqual([]);
    sessions.set([session({ name: "alpha", project: "web", state: "idle" })]);
    expect(names()).toEqual(["project:web", "session:alpha"]);
    sessions.set([
      session({ name: "alpha", project: "web", state: "idle" }),
      session({ name: "beta", project: "web", state: "idle" }),
    ]);
    listedTitles.set(new Map([["beta", "Fix the login page"]]));
    model.filter.set("LOGIN");
    expect(names()).toEqual(["project:web", "session:beta"]);
    model.filter.set("");
    expect(names()).toHaveLength(3);
  });

  it("Back focuses a pinned reader that is still open instead of replacing the focused one", async () => {
    const { workspace, model } = await setup();
    const a = workspace.open("reader", reader("a.ts"));
    const b = workspace.open("reader", reader("b.ts"), { side: "right" });
    workspace.focus(a);
    workspace.focus(b);
    expect(model.back()).toBe(true);
    const shown = openViewNodes(workspace.layout.get()).map(({ paneId, props }) => `${paneId}:${props.path}`);
    expect(shown).toEqual([`${a}:a.ts`, `${b}:b.ts`]);
    expect(workspace.focused.get()).toBe(a);
  });

  it("Back focuses a session's open terminal instead of showing it twice", async () => {
    const { workspace, model } = await setup();
    const x = workspace.open("terminal", { session: "x" });
    const y = workspace.open("terminal", { session: "y" }, { side: "right" });
    workspace.focus(x);
    workspace.focus(y);
    model.back();
    const sessions = groups(workspace.layout.get()!).flatMap((g) => g.panes.map((p) => p.props.session));
    expect(sessions).toEqual(["x", "y"]);
    expect(workspace.focused.get()).toBe(x);
  });

  it("Back opens a closed file instead of replacing a pinned focused pane", async () => {
    const { workspace, model } = await setup();
    const a = workspace.open("reader", reader("a.ts"));
    const b = workspace.open("reader", reader("b.ts"));
    workspace.close(a);
    workspace.focus(b);
    model.back();
    const shown = openViewNodes(workspace.layout.get()).map(({ props }) => props.path);
    expect(shown).toEqual(["b.ts", "a.ts"]);
  });
});
