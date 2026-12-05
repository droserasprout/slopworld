//! Jukebox palette commands. They drive
//! the same service and rows as the jukebox menu.

import type { AppContext } from "../../app/context";
import { openPaletteAt } from "../../ui/CommandPalette";
import type { MenuItem } from "../../ui/kit/overlay";
import type { Command, CommandChoice } from "../../workspace/commands";
import { openJukeboxHistory, openLikesEditor } from "./JukeboxHistory";
import { openSpotify, serverUnavailable, tuneOptions } from "./jukeboxMenu";

/** Menu rows as palette rows; submenus become nested levels. */
function choices(items: readonly MenuItem[]): CommandChoice[] {
  return items
    .filter((item) => !item.separator && !item.buttons && !item.input)
    .map((item) => ({
      label: item.label,
      enabled: item.disabled ? () => false : undefined,
      children: item.children ? () => choices(item.children!()) : undefined,
      run: item.run,
    }));
}

export function jukeboxCommands(app: AppContext): Command[] {
  const { jukebox, preferences } = app.services;
  const spotify = () => jukebox.output.get() === "host" && !!jukebox.shared.value.get()?.selection?.ncspot;
  const spotifyAvailable = () =>
    !serverUnavailable(app) && !!app.hub.capabilities.get()?.ncspot && !jukebox.hidden.get().includes("spotify");
  const tune = () => choices(tuneOptions(app));
  const device = () => preferences.layers.get().device;
  const recognizable = () => {
    const playback = jukebox.playback.get();
    return (
      !!app.hub.capabilities.get()?.songrec &&
      !jukebox.recognition.get().running &&
      playback.phase === "playing" &&
      !playback.spotify &&
      !playback.playlist
    );
  };
  return [
    {
      id: "jukebox.previous",
      title: "Previous",
      category: "Jukebox",
      enabled: () => !spotify(),
      run: () => jukebox.previous(),
    },
    { id: "jukebox.next", title: "Next", category: "Jukebox", enabled: () => !spotify(), run: () => jukebox.next() },
    {
      id: "jukebox.spotify",
      title: "Open Spotify Player",
      category: "Jukebox",
      enabled: spotifyAvailable,
      run: () => openSpotify(app),
    },
    { id: "jukebox.mute", title: "Mute", category: "Jukebox", run: () => jukebox.mute(!jukebox.muted.get()) },
    { id: "jukebox.random", title: "Random", category: "Jukebox", run: () => jukebox.shuffle() },
    {
      id: "jukebox.tune",
      title: "Tune",
      category: "Jukebox",
      children: tune,
      run: () => openPaletteAt(app, { title: "Jukebox: Tune", command: "jukebox.tune", entries: tune }),
    },
    { id: "jukebox.like", title: "Like", category: "Jukebox", run: () => void jukebox.like() },
    { id: "jukebox.history", title: "History", category: "Jukebox", run: openJukeboxHistory },
    {
      id: "jukebox.recognize",
      title: "Recognize",
      category: "Jukebox",
      enabled: recognizable,
      run: () => void jukebox.recognize(),
    },
    {
      id: "jukebox.cancel-recognition",
      title: "Cancel recognition",
      category: "Jukebox",
      enabled: () => jukebox.recognition.get().running,
      run: () => jukebox.cancelRecognition(),
    },
    { id: "jukebox.edit-likes", title: "Edit Likes", category: "Jukebox", run: () => void openLikesEditor(app) },
    {
      id: "jukebox.stop-on-exit",
      title: "Toggle Stop on Exit",
      category: "Jukebox",
      run: () => preferences.set("device", "radioStopOnExit", device().radioStopOnExit === false),
    },
  ];
}
