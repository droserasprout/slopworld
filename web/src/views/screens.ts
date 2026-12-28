//! Screens with a list of their own (Code, Tasks, Library): their keys, and what the
//! palette's Refresh and Fold All act on while one is shown. Register them in `views/index.ts`.
//! Queue, Board, Flows and Settings are not registered: `app/commands.ts` holds their keys, and
//! they share only `togglePane` with the screens.

import type { AppContext } from "../app/context";
import { findView, isScreen, type PaneRef } from "../workspace/layout";

export interface Screen {
  readonly id: string;
  readonly title: string;
  /** Command ID; saved key bindings name it. */
  readonly command: string;
  /** Default chords for show/hide. */
  readonly keys: readonly string[];
  /** Whether a pane belongs to this screen. */
  shows(pane: PaneRef): boolean;
  toggle(app: AppContext): void;
  /** View: Refresh while this screen is shown. */
  refresh?(app: AppContext): void;
  /** View: Fold All / Unfold All while this screen is shown. */
  readonly folds?: { allFolded(): boolean; setAll(folded: boolean): void };
}

const screens = new Map<string, Screen>();

export function registerScreens(definitions: readonly Screen[]): void {
  for (const screen of definitions) screens.set(screen.id, screen);
}

export function registeredScreens(): readonly Screen[] {
  return [...screens.values()];
}

/** The registered screen on show. */
export function shownScreen(app: AppContext): Screen | undefined {
  const pane = app.workspace.focusedPane();
  return pane ? registeredScreens().find((screen) => screen.shows(pane)) : undefined;
}

/** Close the view's pane when it has focus, else open it or bring it forward; whether it shows now. */
export function togglePane(app: AppContext, view: string): boolean {
  const { workspace } = app;
  const layout = workspace.layout.get();
  const open = layout && findView(layout, view);
  if (!open) workspace.open(view);
  else if (workspace.focused.get() === open.id) {
    workspace.close(open.id);
    return false;
  } else workspace.focus(open.id);
  return true;
}

/** `togglePane` for a screen, which takes the focus into its list. */
export function toggleScreen(app: AppContext, view: string): void {
  if (togglePane(app, view)) app.workspace.requestScreenFocus();
}

/** Back to the pane used before the screens, if there is one. */
export function leaveScreens(app: AppContext): boolean {
  const last = app.workspace.lastPane((pane) => !isScreen(pane));
  if (last) app.workspace.focus(last.id);
  return !!last;
}
