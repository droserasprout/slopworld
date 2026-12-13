import { describe, expect, it } from "vitest";
import { type KeyRow, rowKeyStep } from "../src/sidebar/browse/keyboardRows";

// checkout (open) > src (open) > main.ts, then a folded checkout and a plain list row.
const tree: KeyRow[] = [
  { level: 1, expanded: true },
  { level: 2, expanded: true },
  { level: 3 },
  { level: 1, expanded: false },
];

describe("sidebar tab row keys", () => {
  it("moves between rows and stops at either end without releasing the arrow", () => {
    expect(rowKeyStep(tree, -1, "ArrowDown", false)).toEqual({ kind: "focus", index: 0 });
    expect(rowKeyStep(tree, -1, "ArrowUp", false)).toEqual({ kind: "focus", index: 0 });
    expect(rowKeyStep(tree, 1, "ArrowDown", false)).toEqual({ kind: "focus", index: 2 });
    expect(rowKeyStep(tree, 3, "ArrowDown", false)).toEqual({ kind: "focus", index: 3 });
    expect(rowKeyStep(tree, 0, "ArrowUp", false)).toEqual({ kind: "focus", index: 0 });
    expect(rowKeyStep(tree, 2, "Home", false)).toEqual({ kind: "focus", index: 0 });
    expect(rowKeyStep(tree, 0, "End", false)).toEqual({ kind: "focus", index: 3 });
  });

  it("unfolds a folded row, then steps into its first child", () => {
    expect(rowKeyStep(tree, 3, "ArrowRight", false)).toEqual({ kind: "toggle" });
    expect(rowKeyStep(tree, 0, "ArrowRight", false)).toEqual({ kind: "focus", index: 1 });
    // An open row with no children, and a leaf, stay put.
    expect(rowKeyStep([{ level: 1, expanded: true }, { level: 1 }], 0, "ArrowRight", false)).toEqual({
      kind: "focus",
      index: 0,
    });
    expect(rowKeyStep(tree, 2, "ArrowRight", false)).toEqual({ kind: "focus", index: 2 });
  });

  it("folds an open row, else moves to the parent", () => {
    expect(rowKeyStep(tree, 1, "ArrowLeft", false)).toEqual({ kind: "toggle" });
    expect(rowKeyStep(tree, 2, "ArrowLeft", false)).toEqual({ kind: "focus", index: 1 });
    expect(rowKeyStep(tree, 3, "ArrowLeft", false)).toEqual({ kind: "focus", index: 3 });
  });

  it("runs the row's click, double-click and menu", () => {
    expect(rowKeyStep(tree, 2, "Enter", false)).toEqual({ kind: "activate" });
    expect(rowKeyStep(tree, 2, "Enter", true)).toEqual({ kind: "pin" });
    expect(rowKeyStep(tree, 2, "ContextMenu", false)).toEqual({ kind: "menu" });
    expect(rowKeyStep(tree, 2, "F10", true)).toEqual({ kind: "menu" });
    // Plain F10 is the Board's chord; other keys pass through to the global router.
    expect(rowKeyStep(tree, 2, "F10", false)).toBeUndefined();
    expect(rowKeyStep(tree, 2, "a", false)).toBeUndefined();
  });

  it("acts on nothing before a row has focus or when the list is empty", () => {
    expect(rowKeyStep(tree, -1, "Enter", false)).toBeUndefined();
    expect(rowKeyStep(tree, -1, "ArrowLeft", false)).toBeUndefined();
    expect(rowKeyStep([], -1, "ArrowDown", false)).toBeUndefined();
  });
});
