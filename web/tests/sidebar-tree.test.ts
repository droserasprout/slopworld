import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { type SessionView, SessionViewSchema } from "../src/protocol/gen/slopworld_pb";
import { Navigation } from "../src/sidebar/tree/model";
import { type FlatRow, flatten, sessionOrder, type TreeNode } from "../src/sidebar/tree/nodes";
import { agentTree, compareNames, openViewNodes, workspaceTree } from "../src/sidebar/tree/policy";
import { group, groups, type LayoutNode, pane, splitBeside } from "../src/workspace/layout";

type Init = {
  name: string;
  project?: string;
  host?: boolean;
  ephemeral?: boolean;
  intent?: string;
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
    intent: init.intent ?? "",
    launch: { agent: init.host || init.worker ? "" : (init.agent ?? "claude") },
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
      session({ name: "build", project: "p", ephemeral: true, host: true, intent: "run" }),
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

  it("leaves reader sessions out of the tree", () => {
    const roots = tree([session({ name: "view-1", project: "p", host: true, ephemeral: true, intent: "view" })]);
    expect(picture(flatten(roots, new Set()))).toEqual([]);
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
  it("lists file readers and host reader terminals in pane order with collections and pins", () => {
    const reader = pane("reader", { scope: "s", path: "a.ts", source: "files", pinned: "1" });
    const search = pane("reader", { scope: "s", path: "b.ts", source: "search" });
    // Pager, editor and diff sessions are terminals that name their collection.
    const diff = pane("terminal", { session: "diff-a", reader: "files", intent: "diff", scope: "s", path: "a.ts" });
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

describe("workspace tree", () => {
  it("lists every non-terminal pane in an Open section above the sessions", () => {
    const terminal = pane("terminal", { session: "x" });
    const settings = pane("settings");
    const reader = pane("reader", { scope: "s", path: "a.ts", source: "files" });
    const layout = group([terminal, settings, reader], reader.id);
    const roots = workspaceTree(layout, { sessions: [session({ name: "x", project: "p" })], projects: [] });
    expect(picture(flatten(roots, new Set()))).toEqual([
      "[Open]",
      `pane:${settings.id}`,
      `pane:${reader.id}`,
      "#p 0/1",
      "x",
    ]);
    expect(roots[0]!.kind).toBe("section");
    const views = roots[0]!.children;
    expect(views.map((node) => node.kind === "view" && [node.view, node.collection, node.shown])).toEqual([
      ["settings", null, false],
      ["reader", "files", true],
    ]);
    // Folding the section hides its rows; no panes means no section at all.
    expect(picture(flatten(roots, new Set(["section:open"])))).toEqual(["[Open]", "#p 0/1", "x"]);
    expect(workspaceTree(group([terminal]), { sessions: [], projects: [] })).toEqual([]);
  });

  it("keeps an editor without a pane in the Open section, as its session outlives the pane", () => {
    const editor = session({ name: "edit-1", host: true, ephemeral: true, intent: "edit" });
    editor.reader = {
      $typeName: "slopworld.SessionReaderView",
      path: "/c/a.ts",
      key: "a.ts",
      scope: "s",
      pinned: true,
      line: 4,
    };
    const shown = pane("terminal", { session: "edit-1", reader: "files", intent: "edit" });
    // With its pane open, the pane is the row; it is not listed twice.
    const withPane = workspaceTree(group([shown]), { sessions: [editor], projects: [] });
    expect(picture(flatten(withPane, new Set()))).toEqual(["[Open]", `pane:${shown.id}`]);
    // Closing the pane leaves a row that reopens the editor's terminal.
    const roots = workspaceTree(null, { sessions: [editor], projects: [] });
    const node = roots[0]!.children[0]!;
    expect(node.kind === "view" && [node.paneId, node.props]).toEqual([
      "",
      {
        session: "edit-1",
        reader: "files",
        intent: "edit",
        scope: "s",
        key: "a.ts",
        path: "a.ts",
        line: "4",
        label: "",
        pinned: "1",
      },
    ]);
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

describe("close guards", () => {
  it("disposing a replaced guard leaves the newer one for the pane", async () => {
    const { Workspace } = await import("../src/workspace/workspace");
    const workspace = new Workspace(() => true);
    const pane = workspace.open("editor", { path: "a.ts" });
    workspace.dirtyPanes.set(new Set([pane]));
    const asked: string[] = [];
    const disposeOld = workspace.guardClose(pane, () => asked.push("old"));
    workspace.guardClose(pane, () => asked.push("new"));
    disposeOld();
    workspace.close(pane);
    expect(asked).toEqual(["new"]);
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

    // A pager diff shares the Files collection and takes over the same slot.
    openFileView(app, "terminal", { session: "diff-c", reader: "files", intent: "diff", scope: "s", path: "c.ts" }, [
      "session",
    ]);
    expect(files()).toEqual(["files:c.ts"]);
    expect(workspace.focusedPane()?.view).toBe("terminal");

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
    const services = {
      sessions: { find: (name: string) => (name ? session({ name }) : undefined) },
      preferences: { layers: new Value({ shared: {}, device: {} }), set: () => {} },
    } as unknown as ConstructorParameters<typeof SidebarModel>[0];
    return { workspace, model: new SidebarModel(services, workspace) };
  }
  const reader = (path: string) => ({ scope: "s", path, line: "", source: "files", pinned: "1" });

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
