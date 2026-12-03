//! Overlay host: one stack of modal dialogs and popup menus above the workspace.
//!
//! Features open overlays imperatively (`openDialog`, `openMenu`); the host in
//! `Overlays.tsx` renders them. Closing returns keyboard focus to the workspace.

import type { JSX } from "@solidjs/web";
import { Value } from "../../hub/value";

export interface MenuItem {
  readonly label: string;
  readonly detail?: string;
  readonly disabled?: boolean;
  readonly danger?: boolean;
  readonly separator?: boolean;
  /** A submenu; choosing the item replaces the menu with these items in place. */
  readonly children?: () => readonly MenuItem[];
  run?(): void;
}

export type Overlay =
  | { readonly kind: "menu"; readonly id: number; readonly x: number; readonly y: number; readonly items: readonly MenuItem[] }
  | {
      readonly kind: "dialog";
      readonly id: number;
      readonly title: string;
      readonly wide?: boolean;
      render(close: () => void): JSX.Element;
    };

export const overlays = new Value<readonly Overlay[]>([]);
let nextId = 1;

export function closeOverlay(id: number): void {
  overlays.set(overlays.get().filter((o) => o.id !== id));
}

export function openMenu(x: number, y: number, items: readonly MenuItem[]): void {
  const menu: Overlay = { kind: "menu", id: nextId++, x, y, items };
  overlays.set([...overlays.get().filter((o) => o.kind !== "menu"), menu]);
}

/** Open a modal dialog; `render` receives `close`. Returns `close`. */
export function openDialog(title: string, render: (close: () => void) => JSX.Element, options: { wide?: boolean } = {}): () => void {
  const id = nextId++;
  overlays.set([...overlays.get(), { kind: "dialog", id, title, wide: options.wide, render }]);
  return () => closeOverlay(id);
}

/** Yes/no confirmation built into the page (the viewer has no native confirm()). */
export function confirmAction(title: string, message: string, action: string, run: () => void, danger = false): void {
  void import("./Dialogs").then(({ ConfirmBody }) =>
    openDialog(title, (close) => ConfirmBody({ message, action, danger, close, run })),
  );
}
