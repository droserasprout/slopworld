//! Global key routing: which workspace command, if any, a key press runs.

import type { AppContext } from "../app/context";
import { registeredScreens } from "../views/screens";
import { chordOf, normalizeChord } from "../workspace/commands";
import { overlays } from "./kit/overlay";

interface Routed {
  run(): void;
}

export function routeGlobalKey(app: AppContext, e: KeyboardEvent): Routed | null {
  if (e.target instanceof HTMLElement && e.target.matches("[data-keybinding]")) return null;
  // A modal dialog owns the keyboard: chords would act behind it.
  if (overlays.get().some((overlay) => overlay.kind === "dialog")) return null;
  const chord = chordOf(e);
  if (!chord) return null;
  const normal = normalizeChord(chord);
  if (app.workspace.paletteOpen.get() && !app.commands.keysFor("workspace.palette").includes(normal)) return null;
  return app.commands.resolve(normal) ?? focusLastCommand(app, normal);
}

// Ctrl+screen key: jump to that view's latest target instead of toggling the view.
function focusLastCommand(app: AppContext, chord: string): Routed | null {
  if (!chord.startsWith("Ctrl+")) return null;
  const plain = app.commands.resolve(chord.slice("Ctrl+".length));
  if (plain?.id === "focus.agents") return { run: () => app.sidebar.focusLast("agents") };
  const tab = registeredScreens().find(({ command }) => plain?.id === command)?.id;
  return tab ? { run: () => app.sidebar.focusLast(tab) } : null;
}
