//! Owns the daemon jukebox catalog, shared player state, and this client's local source: a
//! station through the daemon relay, the built-in OST station unless chosen otherwise.

import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import { Value } from "../../hub/value";
import { type LocalMedia, LocalPlayback, SPOTIFY_STATION } from "../../platform/audio";
import type { AudioState, JukeboxLike, JukeboxLikes, Station } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
import { type ClientPayload, describeError } from "../../protocol/wire";
import { showNotice } from "../../ui/kit/notice";
import { requireConnection } from "./connection";
import { readLocal, writeLocal } from "./preferences";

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

/** The device preference `radio`: `station:stream`; `ost` names the OST station. */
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
      volume:
        typeof saved.volume === "number" && Number.isFinite(saved.volume)
          ? Math.max(0, Math.min(1, saved.volume))
          : defaults.volume,
      notices: saved.notices === true,
      station:
        typeof saved.station?.station === "string" && typeof saved.station?.stream === "string"
          ? saved.station
          : undefined,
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

/** Likes the web client kept in browser storage before they moved to the daemon. */
interface LegacyLike {
  readonly title: string;
  readonly source: string;
  readonly at: number;
}

const titleRegexes = new Map<string, RegExp | null>();

/** `Station.TryTitleParts`: the station's `title_regex`, case-insensitive, with named
 * `artist` and `title` groups; both must be nonempty. */
export function titleParts(pattern: string | undefined, raw: string): { artist: string; title: string } | undefined {
  if (!pattern || !raw) return undefined;
  let regex = titleRegexes.get(pattern);
  if (regex === undefined) {
    try {
      regex = new RegExp(pattern, "i");
    } catch {
      regex = null;
    }
    titleRegexes.set(pattern, regex);
  }
  const groups = regex?.exec(raw)?.groups;
  const artist = groups?.artist?.trim();
  const title = groups?.title?.trim();
  return artist && title ? { artist, title } : undefined;
}

/** The like timestamp: UTC to the second. */
export function likeStamp(date: Date): string {
  return date.toISOString().replace(/\.\d+Z$/, "Z");
}

export interface Playback {
  phase: "idle" | "starting" | "gesture" | "playing" | "error";
  label: string;
  /** What the UI shows: the recognized song, else the station title through its regex. */
  title: string;
  volume: number;
  error?: string;
  /** The source's own title, before formatting or recognition. */
  raw: string;
  artist: string;
  song: string;
  /** The station's own artist, when its title regex matched. */
  originalArtist: string;
  recognized: boolean;
  spotify: boolean;
  /** The station and stream playing now, for recognition. */
  station?: StationSelection;
  /** The stream is a playlist of known files (the OST): nothing to recognize. */
  playlist: boolean;
}

export interface Recognition {
  running: boolean;
  error: string;
}

export class JukeboxService {
  readonly catalog: Resource<Station[], "jukebox">;
  readonly presets: Resource<Station[], "jukebox">;
  readonly shared: Resource<AudioState | null>;
  readonly output: Value<Output>;
  readonly notices: Value<boolean>;
  readonly hidden = new Value<readonly string[]>([]);
  readonly muted = new Value(false);
  readonly likes: Resource<JukeboxLikes>;
  readonly recognition = new Value<Recognition>({ running: false, error: "" });
  /** This device's station; unset means the OST station's default stream. */
  readonly selection: Value<StationSelection | undefined>;
  readonly notice = new Value("");
  readonly error = new Value("");
  readonly openingSpotify = new Value(false);
  /** librespot's terminal, once this client started or adopted it. */
  readonly spotifyDevice = new Value("");
  readonly canPlay = new Value(false);
  readonly playback = new Value<Playback>({
    phase: "idle",
    label: "",
    title: "",
    volume: defaults.volume,
    raw: "",
    artist: "",
    song: "",
    originalArtist: "",
    recognized: false,
    spotify: false,
    playlist: false,
  });

  #volume: number;
  /** The playlist entry this device plays next; playlists start at their first entry. */
  #entry = 0;
  #revision = 0;
  #lastTitle = "";
  #noticeTimer: ReturnType<typeof setTimeout> | undefined;
  /** The track a recognition result belongs to: source and raw title while playing. */
  #track = "";
  #recognized: { track: string; artist: string; title: string } | undefined;
  #recognizing: AbortController | undefined;

  constructor(
    readonly hub: Hub,
    private readonly radio = new LocalPlayback(),
    private readonly storage = browserStorage(),
  ) {
    const preferences = readPreferences(storage);
    this.likes = new Resource(hub, { load: (hub) => hub.call("jukeboxLikes", "GET") });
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
      if (
        stations &&
        this.output.get() === "local" &&
        this.#localActive() &&
        !this.#localSpotify() &&
        !this.#localStation()
      ) {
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
        void this.#importLegacyLikes();
        return;
      }
      this.cancelRecognition();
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
    if (this.output.get() !== "host" || !this.hub.connected || !this.shared.value.get()?.active)
      return Promise.resolve();
    const generation = this.hub.generation;
    const stopToken = Array.from(globalThis.crypto.getRandomValues(new Uint32Array(4))).join("-");
    return new Promise((resolve) => {
      const finish = () => {
        clearTimeout(timeout);
        offAudio();
        offStatus();
        resolve();
      };
      const offAudio = this.hub.on("audio", ({ stopAck }) => {
        if (this.hub.generation === generation && stopAck === stopToken) finish();
      });
      const offStatus = this.hub.status.subscribe((status) => {
        if (status.kind !== "connected") finish();
      });
      const timeout = setTimeout(finish, 1500);
      if (!this.hub.send({ case: "audio", value: { stopToken, change: { case: "stop", value: {} } } })) finish();
    });
  }

  applyDevicePreferences(device: Readonly<Record<string, unknown>>): void {
    const hidden = Array.isArray(device.radioHiddenSources)
      ? device.radioHiddenSources.filter((source): source is string => typeof source === "string")
      : [];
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
    // Spotify apps choose what librespot plays.
    if (this.#localSpotify()) return;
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

  /** `Radio.CaptureLike` + `JukeboxActions.Like`: one record, appended to the daemon's
   * likes document. */
  async like(): Promise<void> {
    const playback = this.playback.get();
    if (playback.phase !== "playing" || !playback.song) {
      showNotice("nothing is playing", "danger");
      return;
    }
    const like: Omit<JukeboxLike, "$typeName"> = {
      at: likeStamp(new Date()),
      source: playback.label,
      artist: playback.artist,
      title: playback.song,
      originalArtist: playback.originalArtist,
      originalTitle: playback.raw,
    };
    try {
      await this.hub.call("jukeboxLikes", "POST", { body: like });
    } catch (error) {
      showNotice(`could not save liked song: ${describeError(error)}`, "danger");
      return;
    }
    showNotice(`Jukebox: liked ${playback.title}`, "success");
    void this.likes.refresh();
  }

  /** Replace the likes document unless it changed since `original` was read. */
  async saveLikes(text: string, original: string): Promise<void> {
    await this.hub.call("jukeboxLikes", "PUT", { body: { text, original } });
    await this.likes.refresh();
  }

  /** Move likes kept in this browser before they lived on the daemon, oldest first. */
  async #importLegacyLikes(): Promise<void> {
    const saved = readLocal(`${PREFERENCES}.likes`);
    if (!Array.isArray(saved) || !saved.length) return;
    const likes = saved.filter(
      (track): track is LegacyLike =>
        typeof track?.title === "string" && typeof track.source === "string" && Number.isFinite(track.at),
    );
    try {
      for (const like of likes.reverse()) {
        await this.hub.call("jukeboxLikes", "POST", {
          body: {
            at: likeStamp(new Date(like.at)),
            source: like.source,
            title: like.title,
            originalTitle: like.title,
          },
        });
      }
      writeLocal(`${PREFERENCES}.likes`, []);
    } catch {
      // Kept for the next connection.
    }
  }

  /** `Radio.Recognize` on the daemon: it records the station and runs songrec. The
   * result applies only while the same track still plays. */
  async recognize(): Promise<void> {
    const playback = this.playback.get();
    if (playback.phase !== "playing" || playback.spotify || playback.playlist || !playback.station) {
      showNotice("nothing is playing", "danger");
      return;
    }
    if (this.#recognizing) {
      showNotice("recognition is already running", "danger");
      return;
    }
    const abort = new AbortController();
    const track = this.#track;
    this.#recognizing = abort;
    this.recognition.set({ running: true, error: "" });
    showNotice("Jukebox: Recognizing");
    let error = "";
    try {
      const found = await this.hub.call("jukeboxRecognize", "POST", { body: playback.station, signal: abort.signal });
      if (abort.signal.aborted) return;
      if (track !== this.#track) error = "track changed before recognition finished";
      else {
        this.#recognized = { track, artist: found.artist, title: found.title };
        showNotice(`Jukebox: recognized ${found.artist} - ${found.title}`, "success");
        this.#publish();
      }
    } catch (failure) {
      if (abort.signal.aborted) return;
      error = describeError(failure) || "recognition failed";
    } finally {
      if (this.#recognizing === abort) {
        this.#recognizing = undefined;
        this.recognition.set({ running: false, error: abort.signal.aborted ? "" : error });
      }
    }
    if (error) showNotice(error, "danger");
  }

  /** Discard the running recognition without a notice; the daemon stops with the request. */
  cancelRecognition(): void {
    const running = this.#recognizing;
    if (!running) return;
    this.#recognizing = undefined;
    running.abort();
    this.recognition.set({ running: false, error: "" });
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

  /** Spotify on this device: start or adopt librespot, then follow its tracks. Its
   * terminal opens when it still needs the one-time sign-in. */
  async playSpotifyHere(openSession: (session: string) => void): Promise<void> {
    if (this.output.get() !== "local" || !this.hub.connected || !this.hub.capabilities.get()?.librespot) return;
    if (this.openingSpotify.get()) return;
    const generation = this.hub.generation;
    this.#supersede();
    const revision = this.#revision;
    const current = () => this.hub.generation === generation && revision === this.#revision;
    this.muted.set(false);
    this.openingSpotify.set(true);
    try {
      const reply = await this.hub.call("librespot", "POST");
      if (!current()) return;
      if (!reply.ok || !reply.session) throw new Error("The daemon did not start the Spotify device.");
      this.spotifyDevice.set(reply.session);
      this.selection.set({ station: SPOTIFY_STATION, stream: "librespot" });
      this.#save();
      this.#playSpotify();
      if (reply.signIn) {
        await this.hub.refreshSessions(generation);
        if (!current()) return;
        openSession(reply.session);
        showNotice(
          "Spotify: open the link in the terminal and sign in. The browser then fails to load 127.0.0.1; that is expected. Copy that address from the address bar and paste it into the terminal.",
        );
      } else {
        showNotice(
          `Spotify: choose "SlopWorld (${this.hub.capabilities.get()?.hostname || "daemon"})" in a Spotify app.`,
        );
      }
    } catch (error) {
      if (current()) this.error.set(describeError(error));
    } finally {
      if (current()) this.openingSpotify.set(false);
    }
  }

  /** One response per track; each next one follows on with the same identity. */
  #playSpotify(follow = crypto.randomUUID()): void {
    const next = () => {
      if (this.output.get() === "local" && this.selection.get()?.station === SPOTIFY_STATION) this.#playSpotify(follow);
    };
    this.#playLocal({ station: SPOTIFY_STATION, streams: ["librespot"], follow }, next);
  }

  #localSpotify(): boolean {
    return this.output.get() === "local" && this.selection.get()?.station === SPOTIFY_STATION;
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
        if (this.output.get() === "local" && this.selection.get()?.station === station)
          this.playStation(station, stream);
      };
      this.#playLocal({ station, streams: [stream], entry: this.#entry }, advance);
      return;
    }
    this.#playLocal({
      station,
      streams: [
        stream,
        ...nearestStream(selected, requested.rate)
          .filter((entry) => entry.key !== stream)
          .map((entry) => entry.key),
      ],
    });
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
    return this.#changePreset(() =>
      id
        ? this.hub.call("jukeboxPreset", "PUT", { params: { id }, body: preset })
        : this.hub.call("jukeboxPresets", "POST", { body: preset }),
    );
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
    if (this.#localSpotify()) {
      if (this.hub.capabilities.get()?.librespot) this.#playSpotify();
      else this.error.set("Spotify on this device needs librespot on the daemon host.");
      return;
    }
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
    return this.catalog.value
      .get()
      ?.find(
        (station) => station.id === source.station && station.streams.some((stream) => stream.key === source.stream),
      );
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
      if (this.#localSpotify()) return "spotify";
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

  /** `Radio.CurrentParts`: recognized values first, then the station's title regex. */
  #describe(
    base: Pick<Playback, "phase" | "label" | "volume" | "error">,
    raw: string,
    spotify: boolean,
    station?: StationSelection,
  ): Playback {
    const entry = this.catalog.value.get()?.find(({ id }) => id === station?.station);
    const playlist = !!entry?.streams.find(({ key }) => key === station?.stream)?.playlist;
    const track = base.phase === "playing" ? JSON.stringify([spotify, station?.station ?? "", raw]) : "";
    if (track !== this.#track) {
      this.#track = track;
      this.#recognized = undefined;
      this.recognition.set({ ...this.recognition.get(), error: "" });
    }
    const recognized = this.#recognized?.track === track ? this.#recognized : undefined;
    const parts = spotify ? undefined : titleParts(entry?.metadata?.titleRegex, raw);
    const artist = recognized?.artist ?? parts?.artist ?? "";
    const song = recognized?.title ?? parts?.title ?? raw;
    return {
      ...base,
      title: artist ? `${artist} - ${song}` : song,
      raw,
      artist,
      song,
      originalArtist: parts?.artist ?? "",
      recognized: !!recognized,
      spotify,
      station: spotify ? undefined : station,
      playlist,
    };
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
      const spotify = !!selection?.ncspot;
      playback = this.#describe(
        {
          phase: state?.playing ? "playing" : state?.active ? "starting" : state?.error ? "error" : "idle",
          label: spotify ? "Spotify" : this.#stationName(selection?.station),
          volume: state?.volume ?? defaults.volume,
          error: state?.error,
        },
        state?.title?.trim() ?? "",
        spotify,
        selection?.station ? { station: selection.station, stream: selection.stream ?? "" } : undefined,
      );
    } else {
      const state = this.radio.state.get();
      const spotify = this.#localSpotify();
      const source = spotify ? undefined : this.#localSource();
      playback = this.#describe(
        {
          phase: state.phase,
          label: spotify ? "Spotify" : this.#stationName(source?.station),
          volume: this.#volume,
          error: state.phase === "error" ? state.message : undefined,
        },
        state.phase === "playing" ? state.title : "",
        spotify,
        source,
      );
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
      this.storage?.setItem(
        PREFERENCES,
        JSON.stringify({
          output: this.output.get(),
          volume: this.#volume,
          notices: this.notices.get(),
          station: this.selection.get(),
        } satisfies Preferences),
      );
    } catch {
      // Playback remains usable with browser storage disabled.
    }
  }
}
