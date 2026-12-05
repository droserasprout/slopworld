//! The jukebox menu: the same rows from the status bar and
//! the top bar. Playback policy stays in `JukeboxService`; this file only maps its
//! state to rows. Rows reflect state when a level opens.

import type { AppContext } from "../../app/context";
import type { Recognition } from "../../app/services/jukebox";
import type { Station } from "../../protocol/gen/slopworld_pb";
import { openSession } from "../../sidebar/agents/AgentsTree";
import { type MenuItem, openMenu, openMenuUnder } from "../../ui/kit/overlay";
import { openSettings } from "../settings/SettingsView";
import { openJukeboxHistory } from "./JukeboxHistory";

/** The browser's product name for the Output row (`workspace-audio.js` in slopweb). */
export function browserName(agent = globalThis.navigator?.userAgent ?? ""): string {
  if (/Edg(?:e|A|iOS)?\//.test(agent)) return "Edge";
  if (/OPR\//.test(agent)) return "Opera";
  if (/Firefox\/|FxiOS\//.test(agent)) return "Firefox";
  if (/Chrome\/|CriOS\//.test(agent)) return "Chrome";
  if (/Safari\//.test(agent)) return "Safari";
  return "Browser";
}

export function openJukeboxMenu(app: AppContext, anchor?: Element, at?: { x: number; y: number }): void {
  const items = () => jukeboxMenu(app);
  if (anchor) openMenuUnder(anchor, items);
  else openMenu(at?.x ?? 0, at?.y ?? 0, items);
}

/** Why the shared player can't take commands, or undefined when it can (`Radio.ServerUnavailable`). */
export function serverUnavailable(app: AppContext): string | undefined {
  const caps = app.hub.capabilities.get();
  if (!app.hub.connected) return "daemon is offline";
  if (!caps) return "waiting for daemon capabilities";
  if (!caps.audioPlayback) return "host audio output is unavailable";
  if (!app.services.jukebox.shared.value.get()) return "waiting for shared player";
  return undefined;
}

export function jukeboxMenu(app: AppContext): MenuItem[] {
  const { jukebox } = app.services;
  const browser = app.hub.transport.kind === "browser";
  const server = jukebox.output.get() === "host";
  const playback = jukebox.playback.get();
  const playing = playback.phase === "playing" || playback.phase === "starting";
  const spotify = server ? !!jukebox.shared.value.get()?.selection?.ncspot : jukebox.currentSource() === "spotify";
  const canPlay = jukebox.canPlay.get();
  const items: MenuItem[] = [];

  // Now playing, else the shared player's status and selection.
  if (playback.phase === "playing" && playback.title) items.push({ label: playback.title, disabled: true });
  else if (server && playback.label) {
    const status =
      playback.phase === "playing"
        ? "Playing"
        : playback.phase === "starting"
          ? spotify
            ? "Player open"
            : "Starting"
          : "Paused";
    items.push({ label: `${status} · ${playback.label}`, disabled: true });
  }
  const message = jukebox.error.get() || playback.error || (server ? serverUnavailable(app) : undefined);
  if (message) items.push({ label: message, disabled: true, tone: "danger" });

  items.push({
    label: "Transport",
    buttons: [
      { icon: "previous", tip: "Previous", disabled: !canPlay || spotify, run: () => jukebox.previous() },
      playing
        ? { icon: "pause", tip: "Pause", disabled: !canPlay, run: () => jukebox.pause() }
        : { icon: "play", tip: "Play", disabled: !canPlay, run: () => jukebox.play() },
      { icon: "next", tip: "Next", disabled: !canPlay || spotify, run: () => jukebox.next() },
      { icon: "shuffle", tip: "Shuffle", disabled: !canPlay || spotify, run: () => jukebox.shuffle() },
    ],
  });

  items.push({ label: "Tune", children: () => tuneOptions(app) });
  if (browser) items.push({ label: "Output", children: () => outputOptions(app) });
  if (!server && spotify) {
    if (playback.phase === "starting") items.push({ label: spotifyWaiting(app), disabled: true });
    items.push({
      label: "Open Spotify device",
      disabled: !jukebox.spotifyDevice.get(),
      tip: "librespot's terminal: its sign-in and log",
      run: () => openSession(jukebox.spotifyDevice.get(), true),
    });
  } else if (spotify && app.hub.capabilities.get()?.ncspot && !jukebox.hidden.get().includes("spotify")) {
    items.push({ label: "Open Spotify player", run: () => openSpotify(app) });
  } else if (app.hub.capabilities.get()?.songrec) {
    items.push(recognizeRow(app));
  }
  items.push({ label: "Like", disabled: playback.phase !== "playing", run: () => void jukebox.like() });
  items.push({ label: "History", run: openJukeboxHistory });
  if (!browser || server) {
    const device = () => app.services.preferences.layers.get().device;
    items.push({
      label: browser ? "Stop shared player on exit" : "Stop on exit",
      checked: () => device().radioStopOnExit !== false,
      run: () => app.services.preferences.set("device", "radioStopOnExit", device().radioStopOnExit === false),
    });
  }
  items.push({ label: "Settings", run: () => openSettings(app, "audio") });
  return items;
}

/** What to do while librespot has no track: pick its device in a Spotify app. */
export function spotifyWaiting(app: AppContext): string {
  return `Waiting for Spotify · choose "SlopWorld (${app.hub.capabilities.get()?.hostname || "daemon"})" in a Spotify app`;
}

/** Spotify on this device, through librespot. */
export function playSpotifyHere(app: AppContext): void {
  void app.services.jukebox.playSpotifyHere((session) => openSession(session, true));
}

/** `JukeboxMenu.RecognizeRow`: Cancel while running, Retry after a failure. */
export function recognizeLabel(recognition: Recognition): string {
  if (recognition.running) return "Cancel recognition…";
  return recognition.error ? "Recognize (retry)" : "Recognize";
}

function recognizeRow(app: AppContext): MenuItem {
  const { jukebox } = app.services;
  const recognition = jukebox.recognition.get();
  const playback = jukebox.playback.get();
  return {
    label: recognizeLabel(recognition),
    disabled: !recognition.running && (playback.phase !== "playing" || playback.spotify || playback.playlist),
    tip: playback.playlist ? "The soundtrack names its own songs." : undefined,
    run: () => (recognition.running ? jukebox.cancelRecognition() : void jukebox.recognize()),
  };
}

export function openSpotify(app: AppContext): void {
  const { jukebox } = app.services;
  jukebox.setOutput("host");
  void jukebox.openSpotify((session) => openSession(session, true));
}

/** Mark the selected source while it plays; a paused selection stays unmarked. */
function mark(label: string, selected: boolean, playing: boolean): string {
  return selected && playing ? `${label}  ♪` : label;
}

/** `JukeboxMenu.StationOptions`: Spotify, then the catalog, where the OST station leads. */
export function tuneOptions(app: AppContext): MenuItem[] {
  const { jukebox } = app.services;
  const caps = app.hub.capabilities.get();
  const server = jukebox.output.get() === "host";
  const browser = app.hub.transport.kind === "browser";
  const hidden = jukebox.hidden.get();
  const current = jukebox.currentSource();
  const phase = jukebox.playback.get().phase;
  const playing = phase === "playing" || phase === "starting";
  const unavailable = server ? serverUnavailable(app) : undefined;
  const options: MenuItem[] = [];

  const spotifyAvailable = !serverUnavailable(app) && !!caps?.ncspot;
  if (!server && caps?.librespot && !hidden.includes("spotify")) {
    // This device plays Spotify itself, through librespot on the daemon.
    options.push({
      label: mark("Spotify (librespot)", current === "spotify", playing),
      disabled: jukebox.openingSpotify.get(),
      run: () => playSpotifyHere(app),
    });
  } else if ((spotifyAvailable || browser) && !hidden.includes("spotify")) {
    options.push({
      label: mark(
        spotifyAvailable ? "Spotify (ncspot)" : `Spotify · ${serverUnavailable(app) ?? "ncspot is unavailable"}`,
        current === "spotify",
        playing,
      ),
      disabled: !spotifyAvailable,
      run: () => openSpotify(app),
    });
  }
  const blocked = server ? unavailable : caps?.radioRelay ? undefined : "Radio relay unavailable";
  if (blocked) {
    options.push({ label: blocked, disabled: true });
    return options;
  }
  for (const station of jukebox.catalog.value.get() ?? []) {
    if (hidden.includes(station.id) || !station.streams.length) continue;
    const name = station.metadata?.name || station.id;
    const picked = station.streams.find((stream) => current === `${station.id}:${stream.key}`);
    options.push({
      label: picked ? `${name}  -  ${picked.rate} kbps` : name,
      children: () => rateOptions(app, station),
    });
  }
  return options;
}

/** One row per rate, also for a station with a single rate. */
function rateOptions(app: AppContext, station: Station): MenuItem[] {
  const { jukebox } = app.services;
  const current = jukebox.currentSource();
  const phase = jukebox.playback.get().phase;
  const playing = phase === "playing" || phase === "starting";
  return [...station.streams]
    .sort((a, b) => a.rate - b.rate)
    .map((stream) => ({
      label: mark(`${stream.rate} kbps`, current === `${station.id}:${stream.key}`, playing),
      run: () => jukebox.playStation(station.id, stream.key),
    }));
}

/** `JukeboxMenu.OutputOptions`: this device, or the daemon's shared player. */
function outputOptions(app: AppContext): MenuItem[] {
  const { jukebox } = app.services;
  const hostname = app.hub.capabilities.get()?.hostname?.trim();
  const unavailable = serverUnavailable(app);
  return [
    {
      label: `This device — ${browserName()}`,
      checked: () => jukebox.output.get() === "local",
      run: () => jukebox.setOutput("local"),
    },
    {
      label: `Server — ${hostname || "daemon"} (shared)`,
      checked: () => jukebox.output.get() === "host",
      disabled: !!unavailable && jukebox.output.get() !== "host",
      tip: unavailable,
      run: () => jukebox.setOutput("host"),
    },
  ];
}
