//! The jukebox's local output: this browser plays a station through the daemon's media
//! relay, playlists entry by entry, or Spotify through librespot. `JukeboxService` decides
//! between this output and the shared host player and publishes what either plays.

import type { Hub } from "../../hub/hub";
import type { Resource } from "../../hub/resource";
import type { Value } from "../../hub/value";
import { type LocalMedia, type LocalPlayback, SPOTIFY_STATION } from "../../platform/audio";
import type { Station } from "../../protocol/gen/slopworld_pb";

export type Output = "host" | "local";
export type StationSelection = { station: string; stream: string };
export type Direction = "previous" | "next" | "shuffle";
/** The built-in station that plays the soundtrack playlist (`jukebox::OST_STATION`). */
const OST_STATION = "ost";

/** The service state this output reads, and what it asks the service to do. */
interface LocalHost {
  readonly output: Value<Output>;
  readonly catalog: Resource<Station[], "jukebox">;
  readonly selection: Value<StationSelection | undefined>;
  readonly hidden: Value<readonly string[]>;
  readonly error: Value<string>;
  /** Choose this device's station and remember it. */
  select(selection: StationSelection): void;
  /** Start a new user action: earlier replies and errors no longer apply. */
  supersede(): void;
  publish(): void;
  /** Start a station through the service, which unmutes first: a playlist's next entry does. */
  playStation(station: string, stream: string): void;
}

/** Streams by distance from `rate`, the lower rate first on a tie. */
function nearestStream(station: Station, rate = station.defaultRate) {
  return [...station.streams].sort((a, b) => Math.abs(a.rate - rate) - Math.abs(b.rate - rate) || a.rate - b.rate);
}

/** The entry `direction` moves to: wrap, and shuffle never repeats the current entry. */
export function navigate(count: number, current: number, direction: Direction, random = Math.random): number {
  if (count === 0) return -1;
  if (direction === "shuffle") {
    if (current < 0 || count === 1) return Math.floor(random() * count);
    const pick = Math.floor(random() * (count - 1));
    return pick >= current ? pick + 1 : pick;
  }
  if (current < 0) return direction === "previous" ? count - 1 : 0;
  return (current + (direction === "previous" ? -1 : 1) + count) % count;
}

export class LocalOutput {
  /** The playlist entry this device plays next; playlists start at their first entry. */
  #entry = 0;
  #volume: number;

  constructor(
    private readonly hub: Hub,
    readonly radio: LocalPlayback,
    private readonly host: LocalHost,
    volume: number,
  ) {
    this.#volume = volume;
    radio.setVolume(volume);
  }

  get volume(): number {
    return this.#volume;
  }

  setVolume(volume: number): void {
    this.#volume = volume;
    this.radio.setVolume(volume);
  }

  /** Something plays or is starting here. */
  active(): boolean {
    return ["starting", "playing"].includes(this.radio.state.get().phase);
  }

  /** This device plays Spotify through librespot. */
  spotify(): boolean {
    return this.host.output.get() === "local" && this.host.selection.get()?.station === SPOTIFY_STATION;
  }

  /** This device's station: the saved one, else the OST. */
  source(): StationSelection | undefined {
    return this.host.selection.get() ?? this.ostSource();
  }

  /** The catalog entry of this device's selected station, while its stream still exists. */
  station(): Station | undefined {
    const source = this.source();
    if (!source) return undefined;
    return this.host.catalog.value
      .get()
      ?.find(
        (station) => station.id === source.station && station.streams.some((stream) => stream.key === source.stream),
      );
  }

  /** The OST station at its default stream, when the catalog has it. */
  ostSource(): StationSelection | undefined {
    const station = this.host.catalog.value.get()?.find(({ id }) => id === OST_STATION);
    const stream = station && (station.streams.find(({ rate }) => rate === station.defaultRate) ?? station.streams[0]);
    return stream && { station: OST_STATION, stream: stream.key };
  }

  /** The visible station `direction` moves to, at the stream nearest the current rate. */
  step(direction: Direction): StationSelection | undefined {
    const source = this.source();
    const hidden = this.host.hidden.get();
    const stations =
      this.host.catalog.value.get()?.filter((station) => station.streams.length && !hidden.includes(station.id)) ?? [];
    const index = stations.findIndex((station) => station.id === source?.station);
    const rate = stations[index]?.streams.find((stream) => stream.key === source?.stream)?.rate;
    const station = stations[navigate(stations.length, index, direction)];
    return station && { station: station.id, stream: nearestStream(station, rate)[0]!.key };
  }

  /** Play a station's stream through the relay, falling back to its other rates. */
  playStation(station: string, stream: string): void {
    const { host } = this;
    if (!this.hub.connected || !this.hub.capabilities.get()?.radioRelay) {
      host.error.set("Radio relay is unavailable on this connection.");
      return;
    }
    const selected = host.catalog.value.get()?.find((entry) => entry.id === station);
    const requested = selected?.streams.find((entry) => entry.key === stream);
    if (!selected || !requested) {
      host.error.set("This station or stream is no longer available.");
      return;
    }
    host.supersede();
    if (host.selection.get()?.station !== station) this.#entry = 0;
    host.select({ station, stream });
    if (requested.playlist) {
      const advance = () => {
        this.#entry++;
        if (host.output.get() === "local" && host.selection.get()?.station === station)
          host.playStation(station, stream);
      };
      this.#play({ station, streams: [stream], entry: this.#entry }, advance);
      return;
    }
    this.#play({
      station,
      streams: [
        stream,
        ...nearestStream(selected, requested.rate)
          .filter((entry) => entry.key !== stream)
          .map((entry) => entry.key),
      ],
    });
  }

  /** One response per track; each next one follows on with the same identity. */
  playSpotify(follow = crypto.randomUUID()): void {
    const next = () => {
      if (this.spotify()) this.playSpotify(follow);
    };
    this.#play({ station: SPOTIFY_STATION, streams: ["librespot"], follow }, next);
  }

  /** Play this device's selection again. */
  playSelection(): void {
    if (this.spotify()) {
      if (this.hub.capabilities.get()?.librespot) this.playSpotify();
      else this.host.error.set("Spotify on this device needs librespot on the daemon host.");
      return;
    }
    const source = this.source();
    if (source && this.station()) this.playStation(source.station, source.stream);
    else this.host.error.set("The selected radio stream is unavailable. Choose a source in Tune.");
  }

  stop(): void {
    this.radio.stop();
  }

  #play(media: LocalMedia, ended?: () => void): void {
    this.radio.play(media, ended);
    this.host.publish();
  }
}
