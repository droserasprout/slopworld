//! The floating sidebar of narrow screens (phones, a portrait tablet, a landscape phone):
//! the column covers the workspace instead of sitting beside it, so a pick from it
//! folds it to show the pick.

import type { AppContext } from "../app/context";
import { softKeyboardOpen } from "../platform/viewport";

/** Keep in step with the narrow-screen media query in `styles.css`. */
const FLOATING_QUERY = "(max-width: 760px), (pointer: coarse) and (max-height: 520px)";

const matches = (query: string) => typeof matchMedia === "function" && matchMedia(query).matches;

function sidebarFloats(): boolean {
  return matches(FLOATING_QUERY);
}

/**
 * Run a pick from the tree. While the sidebar floats, fold it once the pick is shown,
 * and leave the soft keyboard down when it was down: the pick only shows the pane.
 */
export function pickFromSidebar(app: AppContext, show: () => void): void {
  if (!sidebarFloats()) {
    show();
    return;
  }
  // A narrow window under a mouse has a hardware keyboard and wants the terminal focused.
  app.workspace.quietFocus.set(matches("(pointer: coarse)") && !softKeyboardOpen());
  show();
  if (app.workspace.sidebarVisible.get()) app.workspace.toggleSidebar();
}
