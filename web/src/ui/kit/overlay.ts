//! Overlay host: one stack of modal dialogs and popup menus above the workspace.
//!
//! Features open overlays imperatively (`openMenu`, `openDialog` and the helpers in
//! `prompts.tsx`); the host in `Dialogs.tsx` renders them. Closing returns keyboard
//! focus to the workspace unless another overlay is still open.

import type { JSX } from "@solidjs/web";
import { Value } from "../../hub/value";
import type { IconSlot } from "./Icon";
import type { Box } from "./menuModel";

export type MenuTone = "warn" | "danger" | "host-control";

export interface MenuItem {
  readonly label: string;
  /** Right-hand text: a short value. */
  readonly detail?: string;
  /** Before the label. Rows without one leave the column empty while any row has one. */
  readonly icon?: IconSlot;
  /** A small heading over the rows below it. */
  readonly heading?: boolean;
  /** A normalized chord that acts on the row while its menu is open, shown at the row's end. */
  readonly chord?: string;
  /** What `chord` runs when that is not `run`: the key may ask first where a click does not. */
  readonly onKey?: () => void;
  /** Hover text. */
  readonly tip?: string;
  readonly disabled?: boolean;
  readonly danger?: boolean;
  readonly tone?: MenuTone;
  readonly separator?: boolean;
  /**
   * A tick column. Space flips it and keeps the menu open;
   * a click flips it and normally closes. An accessor reads live state after each flip.
   */
  readonly checked?: boolean | (() => boolean);
  /** With `checked` false: some, not all, of what the row stands for is on (a dash tick). */
  readonly mixed?: boolean;
  /** Leave a multi-selection menu open for pointer and Enter activation too. */
  readonly keepOpen?: boolean;
  /**
   * A submenu, asked for when it opens rather than when the parent is built, so it
   * shows live state. Any click on the row opens it at once; hover opens it after a delay.
   */
  readonly children?: () => readonly MenuItem[];
  /** On a submenu row: the label part runs this and the arrow opens the submenu. */
  readonly toggle?: () => void;
  /** An editable row. The feature validates and submits; Enter submits. */
  readonly input?: {
    readonly placeholder: string;
    /** An error message, or null when the value is acceptable. */
    validate?(value: string): string | null;
    submit(value: string): void;
  };
  /**
   * A strip of icon buttons in one row (the jukebox transport row). The pointer
   * presses a button; keyboard navigation skips the row.
   */
  readonly buttons?: readonly MenuButton[];
  run?(): void;
}

interface MenuButton {
  readonly icon: IconSlot;
  readonly tip: string;
  readonly disabled?: boolean;
  run(): void;
}

interface MenuOptions {
  readonly onClose?: () => void;
  readonly keepFocus?: boolean;
  readonly sheet?: () => JSX.Element;
}

export type MenuItems = readonly MenuItem[] | (() => readonly MenuItem[]);

export type Overlay =
  | {
      readonly kind: "menu";
      readonly id: number;
      /** A point (pointer menus) or a control's screen box (selectors hang under it). */
      readonly at: { readonly x: number; readonly y: number } | Box;
      readonly items: MenuItems;
      /** Called once when the menu closes for any reason. */
      readonly onClose?: () => void;
      /** The control that opened it; a press there is the control's to handle (it closes). */
      readonly source?: Element;
      /** Leave focus where it is, so a touch menu keeps the soft keyboard up. */
      readonly keepFocus?: boolean;
      /** Under this heading, the menu is a sheet at the bottom of a narrow screen. */
      readonly sheet?: () => JSX.Element;
    }
  | {
      readonly kind: "dialog";
      readonly id: number;
      readonly title: string;
      readonly wide?: boolean;
      /** Whether the title carries a close cross. */
      readonly closable?: boolean;
      /** A corner grip resizes it (`Window.resizeable`); every dialog moves by its title. */
      readonly resizable?: boolean;
      /** Smallest size the grip allows: `"initial"` keeps the opening size (`MinimumSize => InitialSize`). */
      readonly minSize?: DialogMinSize;
      render(close: () => void): JSX.Element;
    };

type DialogMinSize = "initial" | { readonly width: number; readonly height: number };

export interface DialogOptions {
  readonly wide?: boolean;
  readonly closable?: boolean;
  readonly resizable?: boolean;
  readonly minSize?: DialogMinSize;
}

export const overlays = new Value<readonly Overlay[]>([]);
let nextId = 1;

export function closeOverlay(id: number): void {
  const closing = overlays.get().find((o) => o.id === id);
  if (!closing) return;
  overlays.set(overlays.get().filter((o) => o.id !== id));
  if (closing.kind === "menu") closing.onClose?.();
}

/** Close every menu, e.g. before the screen they belong to is replaced. */
function closeMenus(): void {
  for (const overlay of overlays.get()) if (overlay.kind === "menu") closeOverlay(overlay.id);
}

/** Rows as groups with a line between them; empty groups leave no line. */
export function menuGroups(...groups: readonly (readonly MenuItem[])[]): MenuItem[] {
  return groups
    .filter((group) => group.length)
    .flatMap((group, index) => (index ? [{ label: "", separator: true }, ...group] : group));
}

/** Open a menu at a point. A new menu replaces any open one. Returns its id. */
export function openMenu(x: number, y: number, items: MenuItems, options: MenuOptions = {}): number {
  return openMenuAt({ x, y }, items, options);
}

/** Open a menu under a control, at least as wide as the control. */
export function openMenuUnder(element: Element, items: MenuItems, options: MenuOptions = {}): number {
  const box = element.getBoundingClientRect();
  return openMenuAt({ x: box.left, y: box.top, width: box.width, height: box.height }, items, {
    ...options,
    source: element,
  });
}

function openMenuAt(
  at: { x: number; y: number } | Box,
  items: MenuItems,
  options: MenuOptions & { source?: Element },
): number {
  // A second press on the control that opened the menu closes it.
  const shown = options.source && overlays.get().find((each) => each.kind === "menu" && each.source === options.source);
  closeMenus();
  if (shown) return shown.id;
  const menu: Overlay = {
    kind: "menu",
    id: nextId++,
    at,
    items,
    onClose: options.onClose,
    source: options.source,
    keepFocus: options.keepFocus,
    sheet: options.sheet,
  };
  overlays.set([...overlays.get(), menu]);
  return menu.id;
}

/** Open a modal dialog; `render` receives `close`. Returns `close`. */
export function openDialog(
  title: string,
  render: (close: () => void) => JSX.Element,
  options: DialogOptions = {},
): () => void {
  // A dialog takes the keyboard; a menu left open behind it would keep stale actions.
  closeMenus();
  const id = nextId++;
  overlays.set([
    ...overlays.get(),
    { kind: "dialog", id, title, ...options, closable: options.closable ?? true, render },
  ]);
  return () => closeOverlay(id);
}

/** Yes/no confirmation built into the page (the viewer has no native confirm()). */
export function confirmAction(title: string, message: string, action: string, run: () => void, danger = false): void {
  void import("./prompts").then(({ showAlert }) =>
    showAlert({ title, message, primary: action, onPrimary: run, secondary: "Cancel", danger }),
  );
}
