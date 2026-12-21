//! The demo's jukebox: the OST station, played straight from the book site that hosts the
//! soundtrack for every daemon (`jukebox::OST_PLAYLIST`), since no relay stands in between.

import type { JukeboxService } from "../app/services/jukebox";
import { LocalPlayback, type RelayUrl } from "../platform/audio";
import { media } from "../protocol/gen/routes";

const OST = "https://slopworld.space/ost/";

/** The catalog the demo daemon serves: the built-in OST station alone. */
export const ostCatalog = {
  stations: [
    {
      id: "ost",
      defaultRate: 192,
      metadata: { name: "OST" },
      streams: [{ rate: 192, key: "main", playlist: true }],
    },
  ],
};

interface Track {
  title: string;
  url: string;
}

/** The playlist's entries: each file with its `#EXTINF` title. */
function parse(text: string): Track[] {
  const tracks: Track[] = [];
  let title = "";
  for (const line of text.split(/\r?\n/).map((each) => each.trim())) {
    if (line.startsWith("#EXTINF:")) title = line.slice(line.indexOf(",") + 1).trim();
    else if (line && !line.startsWith("#")) {
      tracks.push({ title, url: new URL(line, OST).href });
      title = "";
    }
  }
  return tracks;
}

/** A local player whose relay is the book site: entries wrap past the end, as the relay's do,
 * and the title poll reads the entry's playlist title. */
export function ostPlayback(): LocalPlayback {
  let tracks: Track[] = [];
  void fetch(`${OST}ost.m3u`)
    .then((response) => (response.ok ? response.text() : ""))
    .then((text) => {
      tracks = parse(text);
    })
    .catch(() => undefined);
  /** What the current listener plays, for its title poll. */
  const playing = new Map<string, string>();
  const relay: RelayUrl = (route, query) => {
    const listener = query.get("listener") ?? "";
    if (route === media.radioRelayTitle) {
      return `data:application/json,${encodeURIComponent(JSON.stringify({ title: playing.get(listener) ?? "" }))}`;
    }
    const track = tracks.length ? tracks[Number(query.get("entry") ?? 0) % tracks.length] : undefined;
    if (route !== media.radioRelay || !track) return `${OST}unavailable`;
    playing.clear();
    playing.set(listener, track.title);
    return track.url;
  };
  return new LocalPlayback(undefined, undefined, undefined, relay);
}

/** `{ type: OST_MESSAGE, action }` from the page: the hero's jukebox was clicked. */
const OST_MESSAGE = "slop-demo-ost";

/** The hero's jukebox plays the OST in the demo's own player: `play` starts it unless it
 * plays already, `toggle` also pauses it. A click before the catalog is in plays once it arrives. */
export function answerJukebox(jukebox: JukeboxService): void {
  addEventListener("message", (event) => {
    const data = event.data as { type?: unknown; action?: unknown } | null;
    if (event.origin !== location.origin || data?.type !== OST_MESSAGE) return;
    if (["playing", "starting"].includes(jukebox.playback.get().phase)) {
      if (data.action === "toggle") jukebox.pause();
      return;
    }
    if (jukebox.catalog.value.get()) {
      jukebox.pickOst();
      return;
    }
    const off = jukebox.catalog.value.subscribe((catalog) => {
      if (!catalog) return;
      off();
      jukebox.pickOst();
    });
  });
}
