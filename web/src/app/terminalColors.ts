//! Reports the terminal palette's default colors, with which the daemon answers programs that ask
//! whether their background is light or dark. One answer serves every client, so only the
//! focused window reports.

import { appearance, terminalPalette } from "../ui/themes/themes";
import type { AppContext } from "./context";

export function bindTerminalColors({ hub, services: { preferences } }: Pick<AppContext, "hub" | "services">): void {
  let reported = "";
  const report = () => {
    if (!document.hasFocus()) return;
    const { fg, bg } = terminalPalette(preferences.layers.get().shared, appearance.get()).theme;
    const key = JSON.stringify([fg, bg]);
    if (key === reported) return;
    const packed = ([r, g, b]: typeof fg) => (r << 16) | (g << 8) | b;
    if (hub.send({ case: "terminalColors", value: { foreground: packed(fg), background: packed(bg) } })) reported = key;
  };
  const again = () => {
    reported = "";
    report();
  };
  hub.onConnected(again);
  // Another client may have reported since this window was last focused.
  window.addEventListener("focus", again);
  appearance.subscribe(report);
  preferences.layers.subscribe(report);
}
