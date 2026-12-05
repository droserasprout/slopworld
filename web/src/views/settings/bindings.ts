//! Apply accepted preferences to the existing command, font and file owners.

import type { AppContext } from "../../app/context";
import { sourceKey } from "../../app/services/jukebox";
import { object } from "../../app/services/preferences";
import { DEFAULT_TERMINAL_FONT, setTerminalFont, terminalFontPreference } from "../../platform/fonts";

export function bindPreferences(app: AppContext): void {
  const { preferences, files, jukebox } = app.services;
  let shortcuts: unknown;
  let updatingFont = false;
  const legacyFont = terminalFontPreference.get();
  let hasFamily = false;
  let hasSize = false;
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
    hasFamily ||= typeof device.terminalFont === "string";
    hasSize ||= typeof device.terminalSize === "number";
    const family =
      typeof device.terminalFont === "string"
        ? device.terminalFont
        : hasFamily
          ? DEFAULT_TERMINAL_FONT.family
          : legacyFont.family;
    const size =
      typeof device.terminalSize === "number"
        ? device.terminalSize
        : hasSize
          ? DEFAULT_TERMINAL_FONT.size
          : legacyFont.size;
    if (family !== font.family || size !== font.size) {
      updatingFont = true;
      setTerminalFont({ family, size });
      updatingFont = false;
    }
    jukebox.applyDevicePreferences(device);
    const hidden = device.sidebarHiddenFiles === true;
    const ignored = device.sidebarIgnoredFiles === true;
    const options = files.listingOptions.get();
    if (hidden !== options.hidden || ignored !== options.ignored) files.listingOptions.set({ hidden, ignored });
  };
  preferences.layers.subscribe(update);
  jukebox.muted.subscribe((muted) => preferences.set("device", "radioMute", muted));
  jukebox.output.subscribe((output) => {
    // Desktop only offers the daemon output; leave an imported browser output untouched.
    if (app.hub.transport.kind === "browser") preferences.set("device", "radioOutput", output);
  });
  // Unset is the OST station, saved as `ost`.
  jukebox.selection.subscribe((selection) =>
    preferences.set("device", "radio", selection ? sourceKey(selection) : "ost"),
  );
  terminalFontPreference.subscribe(({ size, family }) => {
    if (updatingFont) return;
    preferences.set("device", "terminalSize", size);
    preferences.set("device", "terminalFont", family);
  });
  update();
}
