//! Menu state without rendering: the open chain of levels, keyboard selection and
//! placement. `Menu.tsx` draws it; tests drive it directly.
//!
//! Keyboard selection is independent of the pointer:
//! a menu opened from a focused control may have no useful mouse position.

import type { MenuItem } from "./overlay";

/** How long the pointer rests on a row before its submenu opens. */
export const SUBMENU_DELAY_MS = 180;
const MENU_MIN_WIDTH = 160;

export interface Box {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
}

export interface MenuLevel {
  items: readonly MenuItem[];
  /** Keyboard or pointer selection; -1 is none. */
  selected: number;
  /** The row whose submenu is the next level, or -1. */
  open: number;
  /** Screen y of the parent row this level hangs from (submenus only). */
  readonly anchorY: number;
  /** Rebuilds this level from live state after a toggle. */
  readonly source?: () => readonly MenuItem[];
}

export type KeyOutcome =
  /** The menu used the key; stop it. */
  | "handled"
  /** The menu closed; let the key reach whoever else wants it (a global chord). */
  | "dismissed"
  /** Not the menu's key: an editing key in an input row, or a lone modifier. */
  | "ignored";

export function selectable(item: MenuItem | undefined): boolean {
  return !!item && !item.separator && !item.heading && !item.disabled && !item.buttons;
}

export function isChecked(item: MenuItem): boolean | undefined {
  return typeof item.checked === "function" ? item.checked() : item.checked;
}

/** The first selectable row from `start`, stepping and wrapping; -1 when there is none. */
function findSelectable(items: readonly MenuItem[], start: number, step: 1 | -1): number {
  const count = items.length;
  for (let n = 0; n < count; n++) {
    const i = (((start + step * n) % count) + count) % count;
    if (selectable(items[i])) return i;
  }
  return -1;
}

function checkedRow(items: readonly MenuItem[]): number {
  return items.findIndex((item) => selectable(item) && isChecked(item) === true);
}

export class MenuTree {
  readonly levels: MenuLevel[];
  /** Set once the keyboard moved the selection, so hover stops lighting rows. */
  keyboard = false;
  closed = false;

  constructor(
    items: readonly MenuItem[] | (() => readonly MenuItem[]),
    private readonly hooks: { close(): void; changed(): void },
  ) {
    const source = typeof items === "function" ? items : undefined;
    this.levels = [
      { items: source ? source() : (items as readonly MenuItem[]), selected: -1, open: -1, anchorY: 0, source },
    ];
  }

  get active(): MenuLevel {
    return this.levels[this.levels.length - 1]!;
  }

  /** Pointer arrived on a row. Selection follows it; the caller schedules submenus. */
  hover(depth: number, index: number): void {
    const level = this.levels[depth];
    if (!level || !selectable(level.items[index])) return;
    level.selected = index;
    this.keyboard = false;
    this.hooks.changed();
  }

  /** Open row `index`'s submenu at `depth`; `rowTop` is the row's screen y. */
  openChild(depth: number, index: number, rowTop: number): boolean {
    const level = this.levels[depth];
    const item = level?.items[index];
    if (!level || !selectable(item) || !item!.children) return false;
    if (level.open === index && this.levels.length > depth + 1) return true;
    this.closeBelow(depth);
    // Claimed before the list is asked for, so a row with nothing under it is asked once.
    level.open = index;
    const items = item!.children();
    if (items.length === 0) {
      this.hooks.changed();
      return false;
    }
    this.levels.push({ items, selected: -1, open: -1, anchorY: rowTop, source: item!.children });
    this.hooks.changed();
    return true;
  }

  /** Close every level deeper than `depth`. */
  closeBelow(depth: number): void {
    if (this.levels.length <= depth + 1) return;
    this.levels.length = depth + 1;
    this.levels[depth]!.open = -1;
    this.hooks.changed();
  }

  /** Escape puts the whole tree away: a level dismissed alone would reopen on hover. */
  closeTree(): void {
    if (this.closed) return;
    this.closed = true;
    this.hooks.close();
  }

  /** Act on the active level's row with this chord: open its submenu, else run it. */
  #press(chord: string, rowTop: (depth: number, index: number) => number): boolean {
    const depth = this.levels.length - 1;
    const level = this.active;
    const index = level.items.findIndex((item) => item.chord === chord && selectable(item));
    const item = level.items[index];
    if (!item) return false;
    this.keyboard = true;
    level.selected = index;
    if (item.children) {
      this.#enterChild(depth, rowTop(depth, index));
    } else {
      this.closeTree();
      (item.onKey ?? item.run)?.();
    }
    return true;
  }

  /** Open the selected row's submenu with its first row selected. */
  #enterChild(depth: number, rowTop: number): void {
    if (this.openChild(depth, this.levels[depth]!.selected, rowTop)) {
      const child = this.levels[depth + 1]!;
      child.selected = findSelectable(child.items, 0, 1);
    }
    this.keyboard = true;
    this.hooks.changed();
  }

  /** Run a row. The tree closes first, so the action can open a replacement menu. */
  activate(depth: number, index: number, rowTop = 0): void {
    const level = this.levels[depth];
    const item = level?.items[index];
    if (!level || !selectable(item) || item!.input) return;
    level.selected = index;
    if (item!.children && !item!.toggle) {
      this.openChild(depth, index, rowTop);
      return;
    }
    if (!item!.keepOpen) this.closeTree();
    (item!.toggle ?? item!.run)?.();
    if (item!.keepOpen) this.refresh();
  }

  /**
   * Space on a toggle row flips it and keeps the menu open. Filter callbacks
   * rebuild their lists from live state, so the open levels are asked again and the
   * selection is restored by label.
   */
  toggle(): boolean {
    const level = this.active;
    const item = level.items[level.selected];
    if (!selectable(item) || (item!.checked === undefined && !item!.toggle)) return false;
    (item!.toggle ?? item!.run)?.();
    this.refresh();
    return true;
  }

  /** Ask every level with a live source for its rows again, keeping selection by label. */
  refresh(): void {
    for (const level of this.levels) {
      if (!level.source) continue;
      const selected = level.items[level.selected]?.label;
      const open = level.items[level.open]?.label;
      level.items = level.source();
      level.selected = selected === undefined ? -1 : level.items.findIndex((item) => item.label === selected);
      level.open = open === undefined ? -1 : level.items.findIndex((item) => item.label === open);
    }
    this.hooks.changed();
  }

  move(delta: number): void {
    const level = this.active;
    if (level.items.length === 0) return;
    const direction = delta < 0 ? -1 : 1;
    let steps = Math.abs(delta);
    if (!selectable(level.items[level.selected])) {
      // With no selection, the first arrow moves off the checked row, like a native select.
      const current = checkedRow(level.items);
      if (current >= 0) level.selected = current;
      else {
        level.selected = findSelectable(level.items, direction > 0 ? 0 : level.items.length - 1, direction);
        steps = 0;
      }
    }
    for (let n = 0; n < steps; n++) {
      const next = findSelectable(level.items, level.selected + direction, direction);
      if (next < 0 || next === level.selected) break;
      // Paging stops at the ends instead of wrapping around.
      if (Math.abs(delta) > 1 && (direction > 0 ? next < level.selected : next > level.selected)) break;
      level.selected = next;
    }
    this.keyboard = true;
    this.hooks.changed();
  }

  edge(end: "first" | "last"): void {
    const level = this.active;
    level.selected =
      end === "first" ? findSelectable(level.items, 0, 1) : findSelectable(level.items, level.items.length - 1, -1);
    this.keyboard = true;
    this.hooks.changed();
  }

  /** Enter or Space with no selection acts on the checked row, so it keeps a selector's value. */
  ensureSelection(): void {
    const level = this.active;
    if (selectable(level.items[level.selected])) return;
    const current = checkedRow(level.items);
    level.selected = current >= 0 ? current : findSelectable(level.items, 0, 1);
  }

  /**
   * One key press for the deepest open level. `inputFocused` means an editable row
   * owns editing keys. `rowTop` gives a row's screen y for opening its submenu; `chord` is
   * the press as a normalized chord, for rows with a key of their own.
   */
  key(
    e: { key: string; chord?: string },
    pageSize: number,
    inputFocused: boolean,
    rowTop: (depth: number, index: number) => number,
  ): KeyOutcome {
    if (e.key === "Escape") {
      this.closeTree();
      return "handled";
    }
    if (inputFocused) return "ignored";
    if (["Shift", "Control", "Alt", "Meta", "AltGraph", "Dead"].includes(e.key)) return "ignored";
    if (e.chord && this.#press(e.chord, rowTop)) return "handled";
    const depth = this.levels.length - 1;
    switch (e.key) {
      case " ":
        this.ensureSelection();
        if (this.toggle()) return "handled";
        this.closeTree();
        return "dismissed";
      case "ArrowUp":
        this.move(-1);
        return "handled";
      case "ArrowDown":
        this.move(1);
        return "handled";
      case "PageUp":
        this.move(-Math.max(1, pageSize));
        return "handled";
      case "PageDown":
        this.move(Math.max(1, pageSize));
        return "handled";
      case "Home":
        this.edge("first");
        return "handled";
      case "End":
        this.edge("last");
        return "handled";
      case "Enter": {
        this.ensureSelection();
        const level = this.active;
        if (level.selected >= 0) this.activate(depth, level.selected, rowTop(depth, level.selected));
        this.keyboard = true;
        return "handled";
      }
      case "ArrowRight": {
        this.ensureSelection();
        this.#enterChild(depth, rowTop(depth, this.active.selected));
        return "handled";
      }
      case "ArrowLeft":
        if (depth > 0) this.closeBelow(depth - 1);
        this.keyboard = true;
        return "handled";
      default:
        // Any other key dismisses the menu and stays unused, so a global shortcut
        // can act on the same press.
        this.closeTree();
        return "dismissed";
    }
  }
}

/**
 * A root menu: at the pointer, or under (else over) an anchor control. Selector menus
 * are at least as wide as their control. Always kept on screen.
 */
export function placeRoot(
  size: { width: number; height: number },
  at: { x: number; y: number } | Box,
  screen: { width: number; height: number },
): Box {
  const anchor = "width" in at ? at : null;
  const width = Math.min(Math.max(size.width, anchor?.width ?? 0), screen.width);
  const height = Math.min(size.height, screen.height);
  let x = at.x;
  let y = anchor ? anchor.y + anchor.height : at.y;
  if (anchor && y + height > screen.height && anchor.y - height >= 0) y = anchor.y - height;
  x = clamp(x, 0, screen.width - width);
  y = clamp(y, 0, screen.height - height);
  return { x, y, width, height };
}

/**
 * A submenu beside its parent. It prefers a side clear of the
 * screen edge and of every ancestor, even if it must narrow; when both sides are
 * clear or blocked, it takes the side with room for its width, else the roomier one.
 * Neighbouring menus share `seam` pixels of border.
 */
export function placeSubmenu(
  parent: Box,
  ancestors: readonly Box[],
  wanted: { width: number; height: number },
  anchorY: number,
  screen: { width: number; height: number },
  minWidth = MENU_MIN_WIDTH,
  seam = 1,
): Box {
  const roomRight = screen.width - (parent.x + parent.width);
  const roomLeft = parent.x;
  const y = Math.max(0, Math.min(anchorY, screen.height - wanted.height));
  const rightWidth = Math.min(wanted.width, Math.max(roomRight, minWidth));
  const leftWidth = Math.min(wanted.width, Math.max(roomLeft, minWidth));
  const right: Box = { x: Math.max(0, parent.x + parent.width - seam), y, width: rightWidth, height: wanted.height };
  const left: Box = { x: Math.max(0, parent.x - leftWidth + seam), y, width: leftWidth, height: wanted.height };
  let rightClear = right.x + right.width <= screen.width;
  let leftClear = left.x + left.width <= screen.width;
  for (const ancestor of ancestors) {
    rightClear &&= !overlaps(right, ancestor, seam);
    leftClear &&= !overlaps(left, ancestor, seam);
  }
  const onRight = rightClear !== leftClear ? rightClear : wanted.width <= roomRight || roomRight >= roomLeft;
  const placed = { ...(onRight ? right : left) };
  placed.width = Math.min(placed.width, screen.width);
  placed.x = clamp(placed.x, 0, screen.width - placed.width);
  return placed;
}

function overlaps(a: Box, b: Box, seam: number): boolean {
  return (
    Math.min(a.x + a.width, b.x + b.width) - Math.max(a.x, b.x) > seam &&
    Math.min(a.y + a.height, b.y + b.height) - Math.max(a.y, b.y) > 0
  );
}

function clamp(value: number, min: number, max: number): number {
  return Math.max(min, Math.min(value, Math.max(min, max)));
}
