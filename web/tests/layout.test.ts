import { describe, expect, it } from "vitest";
import {
  addTab,
  closePane,
  findPane,
  groups,
  type LayoutNode,
  movePane,
  neighbor,
  pane,
  parseLayout,
  splitBeside,
} from "../src/workspace/layout";

const ids = (node: LayoutNode | null) => (node ? groups(node).map((g) => g.panes.map((p) => p.props.n)) : []);

describe("layout", () => {
  it("adds tabs to one group and activates the new pane", () => {
    const a = pane("terminal", { n: "a" });
    const b = pane("terminal", { n: "b" });
    const root = addTab(addTab(null, a), b);
    expect(ids(root)).toEqual([["a", "b"]]);
    expect(root.kind === "group" && root.active).toBe(b.id);
  });

  it("splits in the same direction share the host's slot instead of nesting", () => {
    const a = pane("t", { n: "a" });
    let root: LayoutNode = addTab(null, a);
    root = splitBeside(root, a.id, pane("t", { n: "b" }), "right");
    root = splitBeside(root, a.id, pane("t", { n: "c" }), "right");
    expect(root.kind).toBe("split");
    if (root.kind !== "split") return;
    expect(root.children).toHaveLength(3);
    expect(ids(root)).toEqual([["a"], ["c"], ["b"]]);
    expect(root.sizes.reduce((x, y) => x + y)).toBeCloseTo(1);
    expect(root.sizes[0]).toBeCloseTo(0.25);
  });

  it("closing the last pane of a group collapses the split", () => {
    const a = pane("t", { n: "a" });
    const b = pane("t", { n: "b" });
    const root = splitBeside(addTab(null, a), a.id, b, "down");
    const closed = closePane(root, b.id)!;
    expect(closed.kind).toBe("group");
    expect(ids(closed)).toEqual([["a"]]);
    expect(closePane(closed, a.id)).toBeNull();
  });

  it("closing the active tab activates its neighbor", () => {
    const [a, b, c] = ["a", "b", "c"].map((n) => pane("t", { n }));
    let root: LayoutNode = addTab(addTab(addTab(null, a!), b!), c!);
    root = closePane(root, c!.id)!;
    expect(root.kind === "group" && root.active).toBe(b!.id);
  });

  it("finds directional neighbors", () => {
    const a = pane("t", { n: "a" });
    const b = pane("t", { n: "b" });
    const c = pane("t", { n: "c" });
    let root: LayoutNode = splitBeside(addTab(null, a), a.id, b, "right");
    root = splitBeside(root, b.id, c, "down");
    const groupOf = (id: string) => findPane(root, id)!.group.id;
    expect(neighbor(root, groupOf(a.id), "right")).toBe(groupOf(b.id));
    expect(neighbor(root, groupOf(b.id), "down")).toBe(groupOf(c.id));
    expect(neighbor(root, groupOf(c.id), "left")).toBe(groupOf(a.id));
    expect(neighbor(root, groupOf(a.id), "left")).toBeNull();
  });

  it("moves a pane beside another group and removes its old group", () => {
    const a = pane("t", { n: "a" });
    const b = pane("t", { n: "b" });
    const c = pane("t", { n: "c" });
    let root: LayoutNode = splitBeside(addTab(addTab(null, a), c), a.id, b, "right");
    const groupB = findPane(root, b.id)!.group.id;
    root = movePane(root, c.id, groupB, "down");
    expect(ids(root)).toEqual([["a"], ["b"], ["c"]]);
    root = movePane(root, c.id, findPane(root, a.id)!.group.id);
    expect(ids(root)).toEqual([["a", "c"], ["b"]]);
  });

  it("splits a group's own first pane beside that group, not beside another group", () => {
    const a = pane("t", { n: "a" });
    const b = pane("t", { n: "b" });
    const c = pane("t", { n: "c" });
    // [G1(a), G2(b, c)]: b is G2's first pane.
    let root: LayoutNode = splitBeside(addTab(null, a), a.id, b, "right");
    const g2 = findPane(root, b.id)!.group.id;
    root = addTab(root, c, g2);
    const g1 = findPane(root, a.id)!.group;
    root = movePane(root, b.id, g2, "right");
    expect(ids(root)).toEqual([["a"], ["c"], ["b"]]);
    expect(neighbor(root, g2, "right")).toBe(findPane(root, b.id)!.group.id);
    expect(findPane(root, a.id)!.group).toEqual(g1);
  });

  it("parses persisted layouts and drops unknown views", () => {
    const a = pane("terminal", { n: "a" });
    const b = pane("gone", { n: "b" });
    const root = splitBeside(addTab(null, a), a.id, b, "right");
    const parsed = parseLayout(JSON.parse(JSON.stringify(root)), (v) => v === "terminal");
    expect(ids(parsed)).toEqual([["a"]]);
    expect(parseLayout({ kind: "nonsense" }, () => true)).toBeNull();
  });
});
