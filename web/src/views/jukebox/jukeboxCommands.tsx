//! Jukebox palette commands (mod `CommandPalette.Commands` Jukebox rows). They drive
//! the same service and rows as the jukebox menu. Recognize and Edit Likes are not
//! here: the daemon has no recognition route and web likes are not a TOML file.

import type { AppContext } from "../../app/context";
import { openDialog, type MenuItem } from "../../ui/kit/overlay";
import { openPaletteAt } from "../../ui/CommandPalette";
import type { Command, CommandChoice } from "../../workspace/commands";
import { JukeboxHistory } from "../settings/pages/audio";
import { openSpotify, serverUnavailable, tuneOptions } from "./jukeboxMenu";

/** Menu rows as palette rows; submenus become nested levels. */
function choices(items: readonly MenuItem[]): CommandChoice[] {
  return items.filter((item) => !item.separator && !item.buttons && !item.input).map((item) => ({
    label: item.label,
    enabled: item.disabled ? () => false : undefined,
    children: item.children ? () => choices(item.children!()) : undefined,
    run: item.run,
  }));
}

export function jukeboxCommands(app: AppContext): Command[] {
  const { jukebox, preferences } = app.services;
  const spotify = () => jukebox.output.get() === "host" && !!jukebox.shared.value.get()?.selection?.ncspot;
  const spotifyAvailable = () => !serverUnavailable(app) && !!app.hub.capabilities.get()?.ncspot && !jukebox.hidden.get().includes("spotify");
  const tune = () => choices(tuneOptions(app));
  const device = () => preferences.layers.get().device;
  return [
    { id: "jukebox.previous", title: "Previous", category: "Jukebox", enabled: () => !spotify(), run: () => jukebox.previous() },
    { id: "jukebox.next", title: "Next", category: "Jukebox", enabled: () => !spotify(), run: () => jukebox.next() },
    { id: "jukebox.spotify", title: "Open Spotify Player", category: "Jukebox", enabled: spotifyAvailable, run: () => openSpotify(app) },
    { id: "jukebox.mute", title: "Mute", category: "Jukebox", run: () => jukebox.mute(!jukebox.muted.get()) },
    { id: "jukebox.random", title: "Random", category: "Jukebox", run: () => jukebox.shuffle() },
    {
      id: "jukebox.tune", title: "Tune", category: "Jukebox", children: tune,
      run: () => openPaletteAt(app, { title: "Jukebox: Tune", command: "jukebox.tune", entries: tune }),
    },
    { id: "jukebox.like", title: "Like", category: "Jukebox", run: () => jukebox.like() },
    {
      id: "jukebox.history", title: "History", category: "Jukebox",
      run: () => openDialog("Jukebox history", () => <JukeboxHistory />, { wide: true }),
    },
    {
      id: "jukebox.stop-on-exit", title: "Toggle Stop on Exit", category: "Jukebox",
      run: () => preferences.set("device", "radioStopOnExit", device().radioStopOnExit === false),
    },
  ];
}
