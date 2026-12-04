//! Owns the daemon jukebox catalog, shared player state, and this client's local source: a
//! station through the daemon relay, the built-in OST station unless chosen otherwise.
//! Transport follows `Radio` in the mod.

import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import { Value } from "../../hub/value";
import { LocalPlayback, type LocalMedia } from "../../platform/audio";
import type { AudioState, Station } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
import { describeError, type ClientPayload } from "../../protocol/wire";
import { readLocal, writeLocal } from "./preferences";
import { requireConnection } from "./connection";

type Output = "host" | "local";
type StationSelection = { station: string; stream: string };
/** The built-in station that plays the soundtrack playlist (`jukebox::OST_STATION`). */
export const OST_STATION = "ost";
type Direction = "previous" | "next" | "shuffle";
type Preset = RequestOf<"jukeboxPresets", "POST">;
type AudioCommand = Extract<ClientPayload, { case: "audio" }>["value"];

interface Preferences {
  output: Output;
  volume: number;
  notices: boolean;
  station?: StationSelection;
}

/** The device preference `radio`: `station:stream`; the mod's `ost` names the OST station. */
export function sourceKey(source: StationSelection): string {
  return `${source.station}:${source.stream}`;
}

function parseSource(value: string): StationSelection | "ost" | undefined {
  if (value === "ost") return "ost";
  const colon = value.indexOf(":");
  return colon > 0 ? { station: value.slice(0, colon), stream: value.slice(colon + 1) } : undefined;
}

const PREFERENCES = "slopworld.jukebox";
const defaults: Preferences = { output: "host", volume: 0.5, notices: false };

function browserStorage(): Storage | undefined {
  try {
    return typeof window === "undefined" ? undefined : window.localStorage;
  } catch {
    return undefined;
  }
}

function readPreferences(storage?: Storage): Preferences {
  try {
    const saved = JSON.parse(storage?.getItem(PREFERENCES) ?? "{}") as Partial<Preferences>;
    return {
      output: saved.output === "local" ? "local" : "host",
      volume: typeof saved.volume === "number" && Number.isFinite(saved.volume)
        ? Math.max(0, Math.min(1, saved.volume)) : defaults.volume,
      notices: saved.notices === true,
      station: typeof saved.station?.station === "string" && typeof saved.station?.stream === "string"
        ? saved.station : undefined,
    };
  } catch {
    return { ...defaults };
  }
}

/** Streams by distance from `rate`, the lower rate first on a tie (`RadioNavigation.ClosestRate`). */
function nearestStream(station: Station, rate = station.defaultRate) {
  return [...station.streams].sort((a, b) => Math.abs(a.rate - rate) - Math.abs(b.rate - rate) || a.rate - b.rate);
}

/** `RadioNavigation.Index`: wrap, and shuffle never repeats the current entry. */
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

export interface LikedTrack {
  readonly title: string;
  readonly source: string;
  readonly at: number;
}

export interface Playback {
  phase: "idle" | "starting" | "gesture" | "playing" | "error";
  label: string;
  title: string;
  volume: number;
  error?: string;
}

export class JukeboxService {
  readonly catalog: Resource<Station[], "jukebox">;
  readonly presets: Resource<Station[], "jukebox">;
  readonly shared: Resource<AudioState | null>;
  readonly output: Value<Output>;
  readonly notices: Value<boolean>;
  readonly hidden = new Value<readonly string[]>([]);
  readonly muted = new Value(false);
  readonly likes = new Value<readonly LikedTrack[]>([]);
  /** This device's station; unset means the OST station's default stream. */
  readonly selection: Value<StationSelection | undefined>;
  readonly notice = new Value("");
  readonly error = new Value("");
  readonly openingSpotify = new Value(false);
  readonly canPlay = new Value(false);
  readonly playback = new Value<Playback>({ phase: "idle", label: "", title: "", volume: defaults.volume });

  #volume: number;
  /** The playlist entry this device plays next; playlists start at their first entry. */
  #entry = 0;
  #revision = 0;
  #lastTitle = "";
  #noticeTimer: ReturnType<typeof setTimeout> | undefined;

  constructor(
    readonly hub: Hub,
    private readonly radio = new LocalPlayback(),
    private readonly storage = browserStorage(),
  ) {
    const preferences = readPreferences(storage);
    const likes = readLocal(`${PREFERENCES}.likes`);
    if (Array.isArray(likes)) this.likes.set(likes.filter((track): track is LikedTrack =>
      typeof track?.title === "string" && typeof track.source === "string" && Number.isFinite(track.at)));
    // The desktop IPC transport does not expose a streaming media origin.
    this.output = new Value(hub.transport.kind === "browser" ? preferences.output : "host");
    this.notices = new Value(preferences.notices);
    this.#volume = preferences.volume;
    this.selection = new Value<StationSelection | undefined>(preferences.station);
    radio.setVolume(this.#volume);
    this.catalog = new Resource(hub, {
      refreshOn: ["jukebox"],
      load: async (hub) => (await hub.call("jukebox", "GET")).stations,
      applyPush: (_, catalog) => catalog.stations,
      snapshot: true,
    });
    this.presets = new Resource(hub, {
      refreshOn: ["jukebox"],
      load: async (hub) => (await hub.call("jukeboxPresets", "GET")).stations,
    });
    // Published from the "audio" push below, which the connect snapshot also sends.
    this.shared = new Resource<AudioState | null>(hub, {
      load: (hub) => hub.call("audio", "GET"),
      snapshot: true,
    });
    this.catalog.value.subscribe((stations) => {
      // Keep the saved selection so it plays again once the station returns (`RestoreBrowserCatalog`).
      if (stations && this.output.get() === "local" && this.#localActive() && !this.#localStation()) {
        this.radio.stop();
        this.error.set("The selected radio stream is no longer in the catalog.");
      }
      this.#publish();
    });
    hub.on("audio", (state) => {
      if (!state.requestId && !state.stopAck) this.shared.publish(state);
    });
    this.shared.value.subscribe(() => this.#publish());
    radio.state.subscribe(() => this.#publish());
    hub.capabilities.subscribe(() => this.#publish());
    hub.status.subscribe((status) => {
      if (status.kind === "connected") {
        this.#publish();
        return;
      }
      this.#supersede();
      this.shared.publish(null);
      this.radio.stop();
    });
    this.shared.retain();
    this.catalog.retain();
    this.#publish();
  }

  closeLocal(): void {
    this.radio.stop();
  }

  stopForExit(): Promise<void> {
    this.closeLocal();
    if (this.output.get() !== "host" || !this.hub.connected || !this.shared.value.get()?.active) return Promise.resolve();
    const generation = this.hub.generation;
    const stopToken = Array.from(globalThis.crypto.getRandomValues(new Uint32Array(4))).join("-");
    return new Promise((resolve) => {
      const finish = () => { clearTimeout(timeout); offAudio(); offStatus(); resolve(); };
      const offAudio = this.hub.on("audio", ({ stopAck }) => {
        if (this.hub.generation === generation && stopAck === stopToken) finish();
      });
      const offStatus = this.hub.status.subscribe((status) => { if (status.kind !== "connected") finish(); });
      const timeout = setTimeout(finish, 1500);
      if (!this.hub.send({ case: "audio", value: { stopToken, change: { case: "stop", value: {} } } })) finish();
    });
  }

  applyDevicePreferences(device: Readonly<Record<string, unknown>>): void {
    const hidden = Array.isArray(device.radioHiddenSources)
      ? device.radioHiddenSources.filter((source): source is string => typeof source === "string") : [];
    this.hidden.set(hidden);
    if (device.radioOutput === "local" || device.radioOutput === "host") this.setOutput(device.radioOutput);
    if (typeof device.radioVolume === "number" && device.radioVolume !== this.#volume) {
      this.#volume = Math.max(0, Math.min(1, device.radioVolume));
      this.radio.setVolume(this.#volume);
      this.#publish();
    }
    // Another device's choice applies here only while this one is not playing.
    const saved = typeof device.radio === "string" ? parseSource(device.radio) : undefined;
    const next = saved === "ost" ? undefined : saved;
    if (saved && next?.station !== this.selection.get()?.station && !this.#localActive()) {
      this.selection.set(next);
      this.#save();
      this.#publish();
    }
    if (typeof device.radioMute === "boolean") this.muted.set(device.radioMute);
  }

  mute(value: boolean): void {
    if (value === this.muted.get()) return;
    this.muted.set(value);
    if (value) this.pause();
    else this.play();
  }

  previous(): void {
    this.#navigate("previous");
  }

  next(): void {
    this.#navigate("next");
  }

  shuffle(): void {
    this.#navigate("shuffle");
  }

  /** `Radio.Navigate`: shared transport on the server; tracks or visible stations here. */
  #navigate(direction: Direction): void {
    if (this.output.get() === "host") {
      if (this.shared.value.get()?.selection?.ncspot) return;
      this.#send({ change: { case: "transport", value: direction }, hiddenSources: [...this.hidden.get()] });
      return;
    }
    const source = this.#localSource();
    const stations = this.#visibleStations();
    const index = stations.findIndex((station) => station.id === source?.station);
    const rate = stations[index]?.streams.find((stream) => stream.key === source?.stream)?.rate;
    const station = stations[navigate(stations.length, index, direction)];
    if (station) this.playStation(station.id, nearestStream(station, rate)[0]!.key);
  }

  like(): void {
    const { phase, title, label } = this.playback.get();
    if (phase !== "playing" || !(title || label)) return;
    const next = [{ title: title || label, source: label, at: Date.now() }, ...this.likes.get()];
    this.likes.set(next);
    writeLocal(`${PREFERENCES}.likes`, next);
  }

  setOutput(output: Output): void {
    if (this.output.get() === output || (output === "local" && this.hub.transport.kind !== "browser")) return;
    this.#supersede();
    this.#lastTitle = "";
    this.radio.stop();
    this.output.set(output);
    this.#save();
    this.#publish();
  }

  setNotices(enabled: boolean): void {
    this.notices.set(enabled);
    if (!enabled) this.notice.set("");
    this.#save();
  }

  playStation(station: string, stream: string): void {
    this.muted.set(false);
    if (this.output.get() === "host") {
      this.#send({ change: { case: "selection", value: { station, stream } }, keepVolume: true });
      return;
    }
    if (!this.hub.connected || !this.hub.capabilities.get()?.radioRelay) {
      this.error.set("Radio relay is unavailable on this connection.");
      return;
    }
    const selected = this.catalog.value.get()?.find((entry) => entry.id === station);
    const requested = selected?.streams.find((entry) => entry.key === stream);
    if (!selected || !requested) {
      this.error.set("This station or stream is no longer available.");
      return;
    }
    this.#supersede();
    if (this.selection.get()?.station !== station) this.#entry = 0;
    this.selection.set({ station, stream });
    this.#save();
    if (requested.playlist) {
      const advance = () => {
        this.#entry++;
        if (this.output.get() === "local" && this.selection.get()?.station === station) this.playStation(station, stream);
      };
      this.#playLocal({ station, streams: [stream], entry: this.#entry }, advance);
      return;
    }
    this.#playLocal({ station, streams: [stream, ...nearestStream(selected, requested.rate)
      .filter((entry) => entry.key !== stream).map((entry) => entry.key)] });
  }

  /** Select and start the OST station (`Radio.PickOst`). */
  pickOst(): void {
    this.muted.set(false);
    if (this.output.get() === "host") {
      this.#transport("ost");
      return;
    }
    const ost = this.#ostSource();
    if (ost) this.playStation(ost.station, ost.stream);
    else this.error.set("The OST station is not in the jukebox catalog.");
  }

  #playLocal(media: LocalMedia, ended?: () => void): void {
    this.radio.play(media, ended);
    this.#publish();
  }

  toggle(): void {
    if (["starting", "playing"].includes(this.playback.get().phase)) this.pause();
    else this.play();
  }

  play(): void {
    this.muted.set(false);
    if (this.output.get() === "host") this.#transport("play");
    else this.#playLocalSelection();
  }

  pause(): void {
    if (this.output.get() === "host") this.#transport("pause");
    else this.radio.stop();
  }

  setVolume(volume: number): void {
    if (!Number.isFinite(volume)) return;
    volume = Math.max(0, Math.min(1, volume));
    if (this.output.get() === "host") {
      this.#send({ volume });
    } else {
      this.#volume = volume;
      this.radio.setVolume(volume);
      this.#save();
      this.#publish();
    }
  }

  async openSpotify(openSession: (session: string) => void): Promise<void> {
    if (this.output.get() !== "host" || !this.hub.connected || !this.hub.capabilities.get()?.ncspot) return;
    if (this.openingSpotify.get()) return;
    const generation = this.hub.generation;
    this.#supersede();
    const revision = this.#revision;
    const current = () => this.hub.generation === generation && revision === this.#revision;
    this.openingSpotify.set(true);
    try {
      const reply = await this.hub.call("ncspot", "POST");
      if (!current()) return;
      if (!reply.ok || !reply.session) throw new Error("The daemon did not return an ncspot session.");
      await this.hub.refreshSessions(generation);
      if (current()) openSession(reply.session);
    } catch (error) {
      if (current()) this.error.set(describeError(error));
    } finally {
      if (current()) this.openingSpotify.set(false);
    }
  }

  savePreset(preset: Preset, id?: string): Promise<void> {
    return this.#changePreset(() => id
      ? this.hub.call("jukeboxPreset", "PUT", { params: { id }, body: preset })
      : this.hub.call("jukeboxPresets", "POST", { body: preset }));
  }

  deletePreset(id: string): Promise<void> {
    return this.#changePreset(() => this.hub.call("jukeboxPreset", "DELETE", { params: { id } }));
  }

  async #changePreset(write: () => Promise<{ ok: boolean }>): Promise<void> {
    const generation = requireConnection(this.hub);
    try {
      if (!(await write()).ok) throw new Error("The daemon did not apply the station change.");
      requireConnection(this.hub, generation);
    } finally {
      if (this.hub.generation === generation) {
        await Promise.all([this.catalog.refresh(), this.presets.refresh()]);
      }
    }
    requireConnection(this.hub, generation);
  }

  #transport(action: "play" | "pause" | "ost"): void {
    this.#send({ change: { case: "transport", value: action }, hiddenSources: [...this.hidden.get()] });
  }

  #send(value: AudioCommand): void {
    if (this.output.get() !== "host") return;
    if (value.change) this.#supersede();
    else this.error.set("");
    if (!this.hub.capabilities.get()?.audioPlayback || !this.hub.send({ case: "audio", value })) {
      this.error.set("Host audio is unavailable on this connection.");
    }
  }

  #supersede(): void {
    this.#revision++;
    this.error.set("");
    this.openingSpotify.set(false);
    this.notice.set("");
  }

  #playLocalSelection(): void {
    const source = this.#localSource();
    if (source && this.#localStation()) this.playStation(source.station, source.stream);
    else this.error.set("The selected radio stream is unavailable. Choose a source in Tune.");
  }

  #localActive(): boolean {
    return ["starting", "playing"].includes(this.radio.state.get().phase);
  }

  /** The catalog entry of this device's selected station, while its stream still exists. */
  #localStation(): Station | undefined {
    const source = this.#localSource();
    if (!source) return undefined;
    return this.catalog.value.get()?.find((station) => station.id === source.station
      && station.streams.some((stream) => stream.key === source.stream));
  }

  #visibleStations(): Station[] {
    const hidden = this.hidden.get();
    return this.catalog.value.get()?.filter((station) => station.streams.length && !hidden.includes(station.id)) ?? [];
  }

  /** The OST station at its default stream, when the catalog has it. */
  #ostSource(): StationSelection | undefined {
    const station = this.catalog.value.get()?.find(({ id }) => id === OST_STATION);
    const stream = station && (station.streams.find(({ rate }) => rate === station.defaultRate) ?? station.streams[0]);
    return stream && { station: OST_STATION, stream: stream.key };
  }

  /** This device's station: the saved one, else the OST. */
  #localSource(): StationSelection | undefined {
    return this.selection.get() ?? this.#ostSource();
  }

  /** The source this client shows as selected: `spotify`, `station:stream`, or empty. */
  currentSource(): string {
    if (this.output.get() === "local") {
      const source = this.#localSource();
      return source ? sourceKey(source) : "";
    }
    const selection = this.shared.value.get()?.selection;
    if (selection?.ncspot) return "spotify";
    return selection?.station ? `${selection.station}:${selection.stream ?? ""}` : "";
  }

  #stationName(id?: string): string {
    return this.catalog.value.get()?.find((station) => station.id === id)?.metadata?.name || id || "";
  }

  #publish(): void {
    const caps = this.hub.capabilities.get();
    const host = this.output.get() === "host";
    // Local output always has the soundtrack; stations additionally need the relay.
    const available = host ? caps?.audioPlayback : true;
    this.canPlay.set(this.hub.connected && !!available);
    let playback: Playback;
    if (host) {
      const state = this.shared.value.get();
      const selection = state?.selection;
      playback = {
        phase: state?.playing ? "playing" : state?.active ? "starting" : state?.error ? "error" : "idle",
        label: selection?.ncspot ? "Spotify" : this.#stationName(selection?.station),
        title: state?.title?.trim() ?? "",
        volume: state?.volume ?? defaults.volume,
        error: state?.error,
      };
    } else {
      const state = this.radio.state.get();
      playback = {
        phase: state.phase,
        label: this.#stationName(this.#localSource()?.station),
        title: state.phase === "playing" ? state.title : "",
        volume: this.#volume,
        error: state.phase === "error" ? state.message : undefined,
      };
    }
    this.playback.set(playback);
    const track = playback.phase === "playing" ? playback.title : "";
    if (track && track !== this.#lastTitle && this.notices.get()) {
      this.notice.set(track);
      clearTimeout(this.#noticeTimer);
      this.#noticeTimer = setTimeout(() => this.notice.set(""), 5000);
    }
    this.#lastTitle = track;
  }

  #save(): void {
    try {
      this.storage?.setItem(PREFERENCES, JSON.stringify({
        output: this.output.get(), volume: this.#volume, notices: this.notices.get(),
        station: this.selection.get(),
      } satisfies Preferences));
    } catch {
      // Playback remains usable with browser storage disabled.
    }
  }
}
