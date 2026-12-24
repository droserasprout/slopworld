//! On narrow screens the agent list covers the workspace, so a pick from it closes the list
//! to show the pick.

import type { AppContext } from "../app/context";
import { narrowScreen } from "../platform/narrow";
import { softKeyboardOpen } from "../platform/viewport";

/** Fingers rather than a mouse: a focused text field raises the soft keyboard. */
export const touchScreen = () => typeof matchMedia === "function" && matchMedia("(pointer: coarse)").matches;

/** Leave the soft keyboard down when it is down: the next focus request only shows its pane. */
export function keepKeyboardDown(app: AppContext): void {
  // A narrow window under a mouse has a hardware keyboard and wants the terminal focused.
  app.workspace.quietFocus.set(touchScreen() && !softKeyboardOpen());
}

/**
 * Run a pick from the agent list. On a narrow screen, close the list once the pick is shown,
 * and leave the soft keyboard down when it was down: the pick only shows the pane.
 */
export function pickFromSidebar(app: AppContext, show: () => void): void {
  if (!narrowScreen.get()) {
    show();
    return;
  }
  keepKeyboardDown(app);
  show();
  app.workspace.agentsOpen.set(false);
}
