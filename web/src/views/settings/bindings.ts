//! Apply accepted preferences to the existing command, font and file owners.

import type { AppContext } from "../../app/context";
import { object } from "../../app/services/preferences";
import { DEFAULT_TERMINAL_FONT, setTerminalFont, terminalFontPreference } from "../../platform/fonts";

export function bindPreferences(app: AppContext): void {
  const { preferences, files } = app.services;
  let shortcuts: unknown;
  let updatingFont = false;
  const update = () => {
    const { shared, device } = preferences.layers.get();
    if (shortcuts !== shared.keybindings) {
      shortcuts = shared.keybindings;
      app.commands.setOverrides(
        Object.fromEntries(
          Object.entries(object(shortcuts)).flatMap(([id, keys]) =>
            Array.isArray(keys) && keys.every((key) => typeof key === "string") ? [[id, keys]] : [],
          ),
        ),
      );
    }
    const font = terminalFontPreference.get();
    const family = typeof device.terminalFont === "string" ? device.terminalFont : DEFAULT_TERMINAL_FONT.family;
    const size = typeof device.terminalSize === "number" ? device.terminalSize : DEFAULT_TERMINAL_FONT.size;
    if (family !== font.family || size !== font.size) {
      updatingFont = true;
      setTerminalFont({ family, size });
      updatingFont = false;
    }
    files.watches.setEnabled(device.watchFiles !== false);
    const hidden = device.sidebarHiddenFiles === true;
    const ignored = device.sidebarIgnoredFiles === true;
    const options = files.listingOptions.get();
    if (hidden !== options.hidden || ignored !== options.ignored) files.listingOptions.set({ hidden, ignored });
  };
  preferences.layers.subscribe(update);
  terminalFontPreference.subscribe(({ size, family }) => {
    if (updatingFont) return;
    preferences.set("device", "terminalSize", size);
    preferences.set("device", "terminalFont", family);
  });
  update();
}
