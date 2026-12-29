import { describe, expect, it } from "vitest";
import type { Services } from "../src/app/services";
import { Value } from "../src/hub/value";
import type { SessionView } from "../src/protocol/gen/slopworld_pb";
import { SidebarModel } from "../src/sidebar/tree/model";
import { groups } from "../src/workspace/layout";
import { Workspace } from "../src/workspace/workspace";

/** Sessions by name; "worker<parent" is a worker of `parent`, and "name!" is stopped. */
function setup(names: readonly string[] = ["a", "b", "c"], project = "") {
  const sessions = names.map((each) => {
    const alive = !each.endsWith("!");
    const [name, parent] = each.replace("!", "").split("<");
    return {
      name,
      label: "",
      project,
      launch: { agent: parent ? "" : "claude" },
      runtime: { alive, state: alive ? "idle" : "down" },
      worker: parent ? { enabled: true, parent } : undefined,
    } as unknown as SessionView;
  });
  const listed = new Value(sessions);
  const layers = new Value<{ device: Record<string, unknown> }>({ device: {} });
  const services = {
    sessions: {
      hub: { sessions: listed, listedTitles: new Value(new Map<string, string>()) },
      list: () => sessions,
      find: (name: string) => sessions.find((session) => session.name === name),
    },
    projects: {
      catalog: { value: new Value([]) },
      projectFilter: new Value(undefined),
      projectVisibility: () => () => true,
    },
    notifications: { pending: new Value([]) },
    inbox: { inbox: { value: new Value(null) } },
    preferences: {
      layers,
      set: (_layer: string, key: string, value: unknown) =>
        layers.set({ device: { ...layers.get().device, [key]: value } }),
    },
  } as unknown as Services;
  const workspace = new Workspace(() => true);
  return { workspace, sessions, listed, model: new SidebarModel(services, workspace) };
}

const session = (workspace: Workspace) => workspace.focusedPane()?.props.session;

describe("sidebar navigation", () => {
  it("steps and wraps through sessions, and picks them by position", () => {
    const { model, workspace } = setup();
    expect(model.stepSession(1)).toBe("a");
    expect(model.stepSession(-1)).toBe("c");
    expect(model.selectPosition(2)).toBe("b");
    expect(session(workspace)).toBe("b");
    expect(model.selectPosition(9)).toBeUndefined();
    expect(session(workspace)).toBe("b");
  });

  it("resumes at the last session after leaving for a file", () => {
    const { model, workspace } = setup();
    model.selectPosition(1);
    model.selectPosition(2);
    workspace.open("reader", { scope: "k", path: "a.md", source: "files" });
    expect(model.focusedSession()).toBeUndefined();
    expect(model.stepSession(1)).toBe("b");
  });

  it("a click on the focused session toggles back to the previous one", () => {
    const { model, workspace } = setup();
    // Nothing before the first session: it stays.
    model.selectPosition(1);
    expect(model.pickSession("a")).toBe("a");
    model.selectPosition(2);
    // Another row shows itself; the focused one goes back, and back again.
    expect(model.pickSession("c")).toBe("c");
    expect(model.pickSession("b")).toBe("a");
    workspace.show("terminal", { session: "a" });
    expect(model.pickSession("a")).toBe("b");
    // Leaving for a file and coming back keeps the pair.
    workspace.open("reader", { scope: "k", path: "a.md", source: "files" });
    expect(model.pickSession("a")).toBe("a");
    model.stepSession(1);
    expect(session(workspace)).toBe("a");
    expect(model.pickSession("a")).toBe("b");
  });

  it("does not toggle back to a session that is gone", () => {
    const { model, sessions } = setup();
    model.selectPosition(1);
    model.selectPosition(2);
    sessions.splice(0, 1);
    expect(model.pickSession("b")).toBe("b");
  });

  it("steps through open files only", () => {
    const { model, workspace } = setup();
    const first = workspace.open("reader", { scope: "k", path: "a.md", source: "files" });
    const second = workspace.open("reader", { scope: "k", path: "b.md", source: "files" });
    model.selectPosition(1);
    expect(model.stepFile(1)).toBe(second);
    expect(model.stepFile(1)).toBe(first);
  });
});

describe("rolled-up workers", () => {
  const names = (model: SidebarModel) =>
    model.agentRows().flatMap(({ node }) => (node.kind === "session" ? [node.name] : []));
  const row = (model: SidebarModel, name: string) =>
    model.agentRows().find(({ node }) => node.kind === "session" && node.name === name)!.node;
  const crew = ["a", "a1<a", "a2<a", "b", "b1<b", "c"];

  it("show while their agent or one of them has focus", () => {
    const { model, workspace } = setup(crew);
    expect(names(model)).toEqual(["a", "b", "c"]);
    workspace.show("terminal", { session: "a" });
    expect(names(model)).toEqual(["a", "a1", "a2", "b", "c"]);
    workspace.show("terminal", { session: "a2" });
    expect(names(model)).toEqual(["a", "a1", "a2", "b", "c"]);
    // A screen over the terminal changes nothing; another agent does.
    workspace.open("board", {});
    expect(names(model)).toEqual(["a", "a1", "a2", "b", "c"]);
    workspace.show("terminal", { session: "b" });
    expect(names(model)).toEqual(["a", "b", "b1", "c"]);
  });

  it("stay as unfolded or folded by hand, the latter until focus moves on", () => {
    const { model, workspace } = setup(crew);
    model.toggleFold(row(model, "a"));
    expect(names(model)).toEqual(["a", "a1", "a2", "b", "c"]);
    workspace.show("terminal", { session: "b" });
    expect(names(model)).toEqual(["a", "a1", "a2", "b", "b1", "c"]);
    model.toggleFold(row(model, "b"));
    expect(names(model)).toEqual(["a", "a1", "a2", "b", "c"]);
    workspace.show("terminal", { session: "c" });
    workspace.show("terminal", { session: "b" });
    expect(names(model)).toEqual(["a", "a1", "a2", "b", "b1", "c"]);
  });

  it("are stepped through all the same, and take no number", () => {
    const { model, workspace } = setup(crew);
    const seen = crew.map(() => model.stepSession(1));
    expect(seen).toEqual(["a", "a1", "a2", "b", "b1", "c"]);
    expect(names(model)).toEqual(["a", "b", "c"]);
    model.selectPosition(1);
    expect(model.selectPosition(2)).toBe("b");
    expect(session(workspace)).toBe("b");
  });

  it("are listed while a filter looks for them", () => {
    const { model } = setup(crew);
    model.filter.set("b1");
    expect(names(model)).toEqual(["b1"]);
  });
});

describe("stopped agents", () => {
  const rows = (model: SidebarModel) =>
    model
      .agentRows()
      .flatMap(({ node }) =>
        node.kind === "session" ? [node.name] : node.kind === "section" ? [`[${node.label}]`] : [],
      );
  const mixed = ["a", "b!", "c", "d!"];

  it("are all under Stopped, which opens while one of them has focus", () => {
    const { model, workspace } = setup(mixed, "p");
    expect(rows(model)).toEqual(["a", "c", "[Stopped]"]);
    workspace.show("terminal", { session: "b" });
    expect(rows(model)).toEqual(["a", "c", "[Stopped]", "b", "d"]);
    // Still open in a pane, but no longer focused.
    workspace.open("terminal", { session: "a" });
    expect(groups(workspace.layout.get()!).flatMap(({ panes }) => panes.map(({ props }) => props.session))).toContain(
      "b",
    );
    expect(rows(model)).toEqual(["a", "c", "[Stopped]"]);
  });

  it("stay folded by hand over the focused one until focus moves on", () => {
    const { model, workspace } = setup(mixed, "p");
    workspace.show("terminal", { session: "b" });
    model.toggleFold(model.agentRows().find(({ node }) => node.kind === "section")!.node);
    expect(rows(model)).toEqual(["a", "c", "[Stopped]"]);
    workspace.show("terminal", { session: "a" });
    workspace.show("terminal", { session: "b" });
    expect(rows(model)).toEqual(["a", "c", "[Stopped]", "b", "d"]);
  });

  it("stay unfolded when the focused one is renamed", () => {
    const { model, workspace, sessions, listed } = setup(mixed, "p");
    workspace.show("terminal", { session: "b" });
    sessions[1] = { ...sessions[1]!, name: "z" };
    listed.set([...sessions]);
    model.followSessions((name) => (name === "b" ? "z" : name));
    expect(rows(model)).toEqual(["a", "c", "[Stopped]", "d", "z"]);
  });

  it("are not stepped through while folded", () => {
    const { model } = setup(mixed, "p");
    expect([1, 2, 3].map(() => model.stepSession(1))).toEqual(["a", "c", "a"]);
  });
});

describe("view history in the workspace", () => {
  it("records sessions shown in the pane that already had focus", () => {
    const { model, workspace } = setup();
    for (const position of [1, 2, 3]) model.selectPosition(position);
    expect(model.back()).toBe(true);
    expect(session(workspace)).toBe("b");
    expect(model.back()).toBe(true);
    expect(session(workspace)).toBe("a");
    expect(model.back()).toBe(false);
    expect(model.forward()).toBe(true);
    expect(session(workspace)).toBe("b");
  });

  it("records files shown in a preview pane", () => {
    const { model, workspace } = setup();
    const pane = workspace.open("reader", { scope: "k", path: "a.md", source: "files" });
    workspace.replace(pane, "reader", { scope: "k", path: "b.md", source: "files" });
    model.back();
    expect(workspace.focusedPane()?.props.path).toBe("a.md");
  });

  it("a new visit after going back drops what was ahead", () => {
    const { model } = setup();
    for (const position of [1, 2]) model.selectPosition(position);
    model.back();
    model.selectPosition(3);
    expect(model.forward()).toBe(false);
  });

  it("focusing the pane already visited is not a visit", () => {
    const { model, workspace } = setup();
    model.selectPosition(1);
    model.selectPosition(2);
    workspace.focus(workspace.focused.get()!);
    expect(model.back()).toBe(true);
    expect(session(workspace)).toBe("a");
    expect(model.back()).toBe(false);
  });

  it("goes back past a session that is gone without opening it", () => {
    const { model, workspace, sessions } = setup();
    for (const position of [1, 2]) model.selectPosition(position);
    sessions.shift();
    expect(model.back()).toBe(true);
    expect(session(workspace)).toBe("b");
  });

  it("returns to a screen's last view, or opens the screen without one", () => {
    const { model, workspace } = setup();
    model.selectPosition(1);
    model.selectPosition(2);
    const file = workspace.open("reader", { scope: "k", path: "a.md", source: "files" });
    model.focusLast("agents");
    expect(session(workspace)).toBe("b");
    model.focusLast("code");
    expect(workspace.focused.get()).toBe(file);
    model.focusLast("library");
    expect(workspace.focusedPane()?.view).toBe("library");
    // Back to a screen shows its one pane.
    model.focusLast("agents");
    model.back();
    expect(workspace.focusedPane()?.view).toBe("library");
    expect(
      groups(workspace.layout.get()!).flatMap(({ panes }) => panes.filter(({ view }) => view === "library")),
    ).toHaveLength(1);
  });

  it("focuses the tree for Agents without a last session", () => {
    const { model, workspace } = setup();
    model.focusLast("agents");
    expect(workspace.treeFocusRequest.get().at).toBeGreaterThan(0);
  });
});
