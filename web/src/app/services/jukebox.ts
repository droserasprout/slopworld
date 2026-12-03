//! Owns the daemon jukebox catalog, shared player state, and this client's radio selection.

import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import { Value } from "../../hub/value";
import { RadioPlayback } from "../../platform/audio";
import type { AudioState, Station } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
import { describeError, type ClientPayload } from "../../protocol/wire";
import { readLocal, writeLocal } from "./preferences";
import { requireConnection } from "./connection";

type Output = "host" | "local";
type StationSelection = { station: string; stream: string };
type Preset = RequestOf<"jukeboxPresets", "POST">;
type AudioCommand = Extract<ClientPayload, { case: "audio" }>["value"];

interface Preferences {
  output: Output;
  volume: number;
  notices: boolean;
  station?: StationSelection;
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

function nearestStream(station: Station, rate = station.defaultRate) {
  return [...station.streams].sort((a, b) => Math.abs(a.rate - rate) - Math.abs(b.rate - rate) || a.rate - b.rate);
}

function trackLabel(track: string): string {
  return track.replace(/-\d{8}$/, "").replaceAll(/[-_]/g, " ");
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
  readonly selection = new Value<StationSelection | undefined>(undefined);
  readonly notice = new Value("");
  readonly error = new Value("");
  readonly openingSpotify = new Value(false);
  readonly canPlay = new Value(false);
  readonly playback = new Value<Playback>({ phase: "idle", label: "", title: "", volume: defaults.volume });

  #local: StationSelection | undefined;
  #volume: number;
  #revision = 0;
  #lastTitle = "";
  #noticeTimer: ReturnType<typeof setTimeout> | undefined;

  constructor(
    readonly hub: Hub,
    private readonly radio = new RadioPlayback(),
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
    this.#local = preferences.station;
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
      const local = this.#local;
      if (local && stations && !stations.some((station) => station.id === local.station
        && station.streams.some((stream) => stream.key === local.stream))) {
        this.#local = undefined;
        this.radio.stop();
        this.#save();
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
    if (typeof device.radio === "string") {
      const colon = device.radio.indexOf(":");
      if (colon > 0 && this.output.get() === "local" && !this.#local) {
        this.#local = { station: device.radio.slice(0, colon), stream: device.radio.slice(colon + 1) };
        this.selection.set(this.#local);
      }
    }
    if (typeof device.radioMute === "boolean") this.muted.set(device.radioMute);
  }

  mute(value: boolean): void {
    if (value === this.muted.get()) return;
    this.muted.set(value);
    if (value) this.pause();
    else this.play();
  }

  random(): void {
    const hidden = this.hidden.get();
    if (this.output.get() === "host") {
      this.#send({ change: { case: "transport", value: "shuffle" }, hiddenSources: [...hidden] });
      return;
    }
    const choices = this.catalog.value.get()?.filter((station) =>
      !hidden.includes(station.id) && station.id !== this.#local?.station && station.streams.length) ?? [];
    const station = choices[Math.floor(Math.random() * choices.length)];
    if (station) this.playStation(station.id, nearestStream(station)[0]!.key);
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
    if (output === "local" && !this.#local) this.#local = this.#selectedStation();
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
    this.#local = { station, stream };
    this.selection.set(this.#local);
    this.#save();
    this.radio.play(station, [stream, ...nearestStream(selected, requested.rate)
      .filter((entry) => entry.key !== stream).map((entry) => entry.key)]);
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

  next(): void {
    if (this.output.get() === "host") {
      this.#transport("next");
      return;
    }
    const stations = this.catalog.value.get()?.filter((station) => station.streams.length && !this.hidden.get().includes(station.id));
    if (!stations?.length) return;
    const index = stations.findIndex((station) => station.id === this.#local?.station);
    const rate = stations[index]?.streams.find((stream) => stream.key === this.#local?.stream)?.rate;
    const station = stations[(index + 1) % stations.length]!;
    this.playStation(station.id, nearestStream(station, rate)[0]!.key);
  }

  soundtrack(): void {
    this.muted.set(false);
    this.#transport("ost");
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

  #transport(action: "play" | "pause" | "next" | "ost"): void {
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
    const selection = this.#local ?? this.#selectedStation();
    if (selection) this.playStation(selection.station, selection.stream);
  }

  #selectedStation(): StationSelection | undefined {
    const stations = this.catalog.value.get();
    const shared = this.shared.value.get()?.selection;
    const match = stations?.find((station) => station.id === shared?.station);
    if (match && shared?.stream && match.streams.some((stream) => stream.key === shared.stream)) {
      return { station: match.id, stream: shared.stream };
    }
    const station = stations?.find((entry) => entry.streams.length);
    return station && { station: station.id, stream: nearestStream(station)[0]!.key };
  }

  #stationName(id?: string): string {
    return this.catalog.value.get()?.find((station) => station.id === id)?.metadata?.name || id || "";
  }

  #publish(): void {
    const caps = this.hub.capabilities.get();
    const host = this.output.get() === "host";
    const available = host ? caps?.audioPlayback
      : caps?.radioRelay && this.catalog.value.get()?.some((station) => station.streams.length);
    this.canPlay.set(this.hub.connected && !!available);
    let playback: Playback;
    if (host) {
      const state = this.shared.value.get();
      const selection = state?.selection;
      const track = selection?.track ? trackLabel(selection.track) : "";
      playback = {
        phase: state?.playing ? "playing" : state?.active ? "starting" : state?.error ? "error" : "idle",
        label: selection?.ncspot ? "Spotify" : track ? "Soundtrack" : this.#stationName(selection?.station),
        title: state?.title?.trim() || track,
        volume: state?.volume ?? defaults.volume,
        error: state?.error,
      };
    } else {
      const state = this.radio.state.get();
      playback = {
        phase: state.phase,
        label: this.#stationName(this.#local?.station),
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
        output: this.output.get(), volume: this.#volume, notices: this.notices.get(), station: this.#local,
      } satisfies Preferences));
    } catch {
      // Playback remains usable with browser storage disabled.
    }
  }
}
