//! Global key routing: which workspace command, if any, a key press runs.
//!
//! `App.tsx` installs the capture-phase listener; this module owns the decision so it
//! stays testable. Commands and their chords live in `workspace/commands.ts`.

import type { AppContext } from "../app/context";
import { sidebarTabs } from "../sidebar/registry";
import { chordOf, normalizeChord } from "../workspace/commands";
import { overlays } from "./kit/overlay";

interface Routed {
  run(): void;
}

/** The command a global chord runs, or null to leave the key to the focused element. */
export function routeGlobalKey(app: AppContext, e: KeyboardEvent): Routed | null {
  if (e.target instanceof HTMLElement && e.target.matches("[data-keybinding]")) return null;
  // A modal dialog owns the keyboard: chords would act on panes behind it, and the
  // palette would open beneath its backdrop and take focus from it.
  if (overlays.get().some((overlay) => overlay.kind === "dialog")) return null;
  const chord = chordOf(e);
  if (!chord) return null;
  const normal = normalizeChord(chord);
  if (app.workspace.paletteOpen.get() && !app.commands.keysFor("workspace.palette").includes(normal)) return null;
  return app.commands.resolve(normal) ?? focusLastCommand(app, normal);
}

// Ctrl+sidebar key: with the sidebar view's current
// binding, jump to that view's latest target instead of toggling the view.
function focusLastCommand(app: AppContext, chord: string): Routed | null {
  if (!chord.startsWith("Ctrl+")) return null;
  const plain = app.commands.resolve(chord.slice("Ctrl+".length));
  if (plain?.id === "focus.agents") return { run: () => app.sidebar.focusLast("agents") };
  const tab = sidebarTabs().find(({ id }) => plain?.id === `sidebar.${id}`)?.id;
  return tab ? { run: () => app.sidebar.focusLast(tab) } : null;
}
