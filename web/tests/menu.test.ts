import { describe, expect, it, vi } from "vitest";
import { FilterSelection } from "../src/sidebar/filterSelection";
import { fileNameError } from "../src/ui/kit/fileNames";
import { MenuTree, placeRoot, placeSubmenu } from "../src/ui/kit/menuModel";
import type { MenuItem } from "../src/ui/kit/overlay";

function tree(items: readonly MenuItem[] | (() => readonly MenuItem[])) {
  const hooks = { close: vi.fn(), changed: vi.fn() };
  return { tree: new MenuTree(items, hooks), hooks };
}

const key = (t: MenuTree, name: string, page = 3) => t.key({ key: name }, page, false, () => 0);

describe("menu keyboard", () => {
  const rows: MenuItem[] = [
    { label: "a" },
    { label: "-", separator: true },
    { label: "b", disabled: true },
    { label: "c" },
    { label: "d" },
  ];

  it("lands the first arrow on the nearest end without a hover", () => {
    const down = tree(rows).tree;
    key(down, "ArrowDown");
    expect(down.active.selected).toBe(0);
    const up = tree(rows).tree;
    key(up, "ArrowUp");
    expect(up.active.selected).toBe(4);
  });

  it("starts a selector's keyboard selection at its current value, so Enter keeps it", () => {
    const chosen: string[] = [];
    const options = (): MenuItem[] =>
      ["project", "temp", "ask"].map((value) => ({
        label: value,
        checked: value === "temp",
        run: () => chosen.push(value),
      }));
    const enter = tree(options()).tree;
    key(enter, "Enter");
    expect(chosen).toEqual(["temp"]);
    const down = tree(options()).tree;
    key(down, "ArrowDown");
    expect(down.active.selected).toBe(2);
    const up = tree(options()).tree;
    key(up, "ArrowUp");
    expect(up.active.selected).toBe(0);
  });

  it("advances from the hovered row and skips separators and disabled rows", () => {
    const { tree: t } = tree(rows);
    t.hover(0, 0);
    key(t, "ArrowDown");
    expect(t.active.selected).toBe(3);
    key(t, "ArrowDown");
    key(t, "ArrowDown");
    expect(t.active.selected).toBe(0); // single steps wrap
  });

  it("pages without wrapping and jumps to the ends", () => {
    const { tree: t } = tree(rows);
    key(t, "Home");
    key(t, "PageDown", 10);
    expect(t.active.selected).toBe(4);
    key(t, "PageUp", 10);
    expect(t.active.selected).toBe(0);
    key(t, "End");
    expect(t.active.selected).toBe(4);
  });

  it("closes the tree first, then runs the chosen action", () => {
    const order: string[] = [];
    const hooks = { close: () => order.push("close"), changed: () => {} };
    const t = new MenuTree([{ label: "go", run: () => order.push("run") }], hooks);
    key(t, "Enter");
    expect(order).toEqual(["close", "run"]);
  });

  it("runs a row by its own key, or what the key runs instead", () => {
    const ran: string[] = [];
    const items: MenuItem[] = [
      { label: "head", heading: true },
      { label: "open", chord: "T", run: () => ran.push("open") },
      { label: "stop", chord: "S", run: () => ran.push("stop"), onKey: () => ran.push("ask, then stop") },
      { label: "gone", chord: "X", disabled: true, run: () => ran.push("gone") },
      { label: "more", chord: "Tab", children: () => [{ label: "inner", chord: "T", run: () => ran.push("inner") }] },
    ];
    const press = (t: MenuTree, chord: string) => t.key({ key: chord.toLowerCase(), chord }, 3, false, () => 0);
    for (const chord of ["T", "S"]) {
      const { tree: t, hooks } = tree(items);
      expect(press(t, chord)).toBe("handled");
      expect(hooks.close).toHaveBeenCalledOnce();
    }
    expect(ran).toEqual(["open", "ask, then stop"]);
    expect(press(tree(items).tree, "X")).toBe("dismissed");
    // A submenu opens on its first row, and its rows' keys come first.
    const { tree: t } = tree(items);
    press(t, "Tab");
    expect(t.levels).toHaveLength(2);
    expect(t.active.selected).toBe(0);
    press(t, "T");
    expect(ran.at(-1)).toBe("inner");
    // The first arrow skips the heading.
    const { tree: arrows } = tree(items);
    key(arrows, "ArrowDown");
    expect(arrows.active.selected).toBe(1);
  });

  it("lets other keys through after dismissing, but not lone modifiers", () => {
    const { tree: t, hooks } = tree(rows);
    expect(key(t, "Shift")).toBe("ignored");
    expect(hooks.close).not.toHaveBeenCalled();
    expect(key(t, "q")).toBe("dismissed");
    expect(hooks.close).toHaveBeenCalledOnce();
  });

  it("leaves editing keys to a focused input row, except Escape", () => {
    const { tree: t, hooks } = tree(rows);
    expect(t.key({ key: "ArrowDown" }, 3, true, () => 0)).toBe("ignored");
    expect(t.key({ key: "Escape" }, 3, true, () => 0)).toBe("handled");
    expect(hooks.close).toHaveBeenCalledOnce();
  });
});

describe("submenus", () => {
  it("asks for children when opened and walks in and out with arrows", () => {
    const children = vi.fn(() => [{ label: "x" }, { label: "y" }]);
    const { tree: t } = tree([{ label: "more", children }, { label: "plain" }]);
    expect(children).not.toHaveBeenCalled();
    key(t, "ArrowDown");
    key(t, "ArrowRight");
    expect(t.levels).toHaveLength(2);
    expect(t.active.selected).toBe(0);
    key(t, "ArrowDown");
    expect(t.active.selected).toBe(1);
    key(t, "ArrowLeft");
    expect(t.levels).toHaveLength(1);
    expect(t.levels[0]!.open).toBe(-1);
  });

  it("asks an empty submenu once and opens nothing", () => {
    const children = vi.fn(() => []);
    const { tree: t } = tree([{ label: "empty", children }]);
    expect(t.openChild(0, 0, 0)).toBe(false);
    expect(t.openChild(0, 0, 0)).toBe(false);
    expect(t.levels).toHaveLength(1);
    expect(children).toHaveBeenCalledTimes(2);
  });

  it("Escape closes the whole tree, not one level", () => {
    const { tree: t, hooks } = tree([{ label: "more", children: () => [{ label: "x" }] }]);
    t.openChild(0, 0, 0);
    key(t, "Escape");
    expect(hooks.close).toHaveBeenCalledOnce();
  });

  it("runs a split submenu row's toggle on activation instead of opening it", () => {
    const toggle = vi.fn();
    const { tree: t } = tree([{ label: "station", toggle, children: () => [{ label: "preset" }] }]);
    t.activate(0, 0);
    expect(toggle).toHaveBeenCalledOnce();
    expect(t.levels).toHaveLength(1);
  });
});

describe("toggle rows", () => {
  it("refreshes a multi-selection row after pointer or Enter activation without closing", () => {
    let checked = false;
    const { tree: t, hooks } = tree(() => [
      {
        label: "Project",
        checked,
        keepOpen: true,
        run: () => {
          checked = !checked;
        },
      },
    ]);
    t.activate(0, 0);
    expect(t.active.items[0]?.checked).toBe(true);
    key(t, "Enter");
    expect(t.active.items[0]?.checked).toBe(false);
    expect(hooks.close).not.toHaveBeenCalled();
  });

  it("Space flips the row, keeps the menu open and keeps the selection across a rebuild", () => {
    let on = false;
    const { tree: t, hooks } = tree(() => [{ label: "first" }, { label: "flag", checked: on, run: () => (on = !on) }]);
    t.hover(0, 1);
    expect(key(t, " ")).toBe("handled");
    expect(on).toBe(true);
    expect(hooks.close).not.toHaveBeenCalled();
    expect(t.active.items[1]!.checked).toBe(true);
    expect(t.active.selected).toBe(1);
  });

  it("Space on a plain row dismisses like any other key", () => {
    const { tree: t, hooks } = tree([{ label: "plain" }]);
    expect(key(t, " ")).toBe("dismissed");
    expect(hooks.close).toHaveBeenCalledOnce();
  });
});

describe("placement", () => {
  const screen = { width: 1000, height: 800 };

  it("hangs a selector menu under its control, at least as wide, and flips above at the bottom", () => {
    expect(placeRoot({ width: 120, height: 200 }, { x: 10, y: 100, width: 180, height: 24 }, screen)).toEqual({
      x: 10,
      y: 124,
      width: 180,
      height: 200,
    });
    expect(placeRoot({ width: 120, height: 200 }, { x: 10, y: 700, width: 180, height: 24 }, screen).y).toBe(500);
  });

  it("keeps a pointer menu on screen", () => {
    expect(placeRoot({ width: 200, height: 300 }, { x: 950, y: 700 }, screen)).toEqual({
      x: 800,
      y: 500,
      width: 200,
      height: 300,
    });
  });

  it("opens a submenu on the right, or on the left when the right edge is blocked", () => {
    const parent = { x: 100, y: 50, width: 200, height: 300 };
    expect(placeSubmenu(parent, [], { width: 180, height: 100 }, 80, screen).x).toBe(299);
    const nearEdge = { x: 750, y: 50, width: 200, height: 300 };
    const left = placeSubmenu(nearEdge, [], { width: 180, height: 100 }, 80, screen);
    expect(left.x).toBe(750 - 180 + 1);
  });

  it("avoids covering an ancestor menu", () => {
    const grandparent = { x: 500, y: 0, width: 300, height: 400 };
    const parent = { x: 300, y: 50, width: 200, height: 300 };
    const placed = placeSubmenu(parent, [grandparent], { width: 180, height: 100 }, 80, screen);
    expect(placed.x + placed.width).toBeLessThanOrEqual(301);
  });
});

describe("filter selection", () => {
  it("leaves All by checking the catalog, so the clicked row turns off", () => {
    const all = new FilterSelection<string>();
    expect(all.contains("a")).toBe(true);
    const filter = all.toggle("a", ["a", "b"]);
    expect(filter.allSelected).toBe(false);
    expect(filter.contains("a")).toBe(false);
    expect(filter.contains("b")).toBe(true);
    // Changes return a new selection and leave the old one as it was.
    expect(all.contains("a")).toBe(true);
    expect(filter.toggleAll().allSelected).toBe(true);
    expect(filter.toggleAll().toggleAll().contains("b")).toBe(false);
  });
});

describe("file names", () => {
  it("accepts one path component", () => {
    expect(fileNameError("notes.md")).toBeNull();
    expect(fileNameError("  ")).toBe("Enter a name.");
    expect(fileNameError("..")).toBe("Enter a name.");
    expect(fileNameError("a/b")).toBe("Use one file or folder name.");
  });
});
