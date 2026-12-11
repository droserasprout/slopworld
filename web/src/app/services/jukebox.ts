//! Owns the daemon jukebox catalog, shared player state, and this client's choice between
//! the shared host player and its local output (`jukeboxLocal.ts`): a station through the
//! daemon relay, the built-in OST station unless chosen otherwise. `jukeboxTracks.ts` keeps
//! likes and recognition of the song playing.

import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import { Value } from "../../hub/value";
import { LocalPlayback, SPOTIFY_STATION } from "../../platform/audio";
import type { AudioState, Station } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
import { type ClientPayload, describeError } from "../../protocol/wire";
import { showNotice } from "../../ui/kit/notice";
import { requireConnection } from "./connection";
import { type Direction, LocalOutput, type Output, type StationSelection } from "./jukeboxLocal";
import { JukeboxTracks } from "./jukeboxTracks";
import type { PreferencesService } from "./preferences";

export { navigate } from "./jukeboxLocal";
export { likeStamp, type Recognition } from "./jukeboxTracks";

type Preset = RequestOf<"jukeboxPresets", "POST">;
type AudioCommand = Extract<ClientPayload, { case: "audio" }>["value"];

/**
 * What this browser keeps beside the device preferences: track notices follow the
 * browser's notification permission, and the desktop's last-seen playing state is not a choice.
 */
interface BrowserState {
  notices: boolean;
  /** Desktop: the server player was playing when this app last saw it. */
  playing?: boolean;
}

/** The device preference layer that holds this device's output, volume, station, mute and hidden sources. */
export type DevicePreferences = Pick<PreferencesService, "layers" | "set" | "reset">;

/** The device preference `radio`: `station:stream`; `ost` names the OST station. */
function sourceKey(source: StationSelection): string {
  return `${source.station}:${source.stream}`;
}

function parseSource(value: string): StationSelection | "ost" | undefined {
  if (value === "ost") return "ost";
  const colon = value.indexOf(":");
  return colon > 0 ? { station: value.slice(0, colon), stream: value.slice(colon + 1) } : undefined;
}

const BROWSER_STATE = "slopworld.jukebox";
/** This device's volume until it chooses one. */
const DEFAULT_VOLUME = 0.5;

function browserStorage(): Storage | undefined {
  try {
    return typeof window === "undefined" ? undefined : window.localStorage;
  } catch {
    return undefined;
  }
}

function readBrowserState(storage?: Storage): BrowserState {
  try {
    const saved = JSON.parse(storage?.getItem(BROWSER_STATE) ?? "{}") as Partial<BrowserState>;
    return { notices: saved.notices === true, playing: saved.playing === true };
  } catch {
    return { notices: false };
  }
}

/** The device layer's jukebox settings, each undefined while unset or malformed. */
function deviceSettings(device: Readonly<Record<string, unknown>>): {
  output?: Output;
  volume?: number;
  station?: StationSelection;
  stationSaved: boolean;
  muted?: boolean;
  hidden: string[];
} {
  const saved = typeof device.radio === "string" ? parseSource(device.radio) : undefined;
  return {
    output: device.radioOutput === "local" ? "local" : device.radioOutput === "host" ? "host" : undefined,
    volume:
      typeof device.radioVolume === "number" && Number.isFinite(device.radioVolume)
        ? Math.max(0, Math.min(1, device.radioVolume))
        : undefined,
    /** `ost` and an unset value both mean the OST station. */
    station: saved === "ost" ? undefined : saved,
    stationSaved: saved !== undefined,
    muted: typeof device.radioMute === "boolean" ? device.radioMute : undefined,
    hidden: Array.isArray(device.radioHiddenSources)
      ? device.radioHiddenSources.filter((source): source is string => typeof source === "string")
      : [],
  };
}

const titleRegexes = new Map<string, RegExp | null>();

/** Artist and title by the station's `title_regex`, case-insensitive, with named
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

/** The output's raw state, before `#describe` formats its title. */
interface PlaybackSource {
  base: Pick<Playback, "phase" | "label" | "volume" | "error">;
  raw: string;
  spotify: boolean;
  station?: StationSelection;
}

export class JukeboxService {
  readonly catalog: Resource<Station[], "jukebox">;
  readonly presets: Resource<Station[], "jukebox">;
  readonly shared: Resource<AudioState | null>;
  readonly output: Value<Output>;
  readonly notices: Value<boolean>;
  readonly hidden = new Value<readonly string[]>([]);
  readonly muted = new Value(false);
  /** Likes and recognition of the song playing. */
  readonly tracks: JukeboxTracks;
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
    volume: DEFAULT_VOLUME,
    raw: "",
    artist: "",
    song: "",
    originalArtist: "",
    recognized: false,
    spotify: false,
    playlist: false,
  });

  readonly #local: LocalOutput;
  #revision = 0;
  #lastTitle = "";
  #playing: boolean;
  /** The connection generation whose first server state was checked for a resume. */
  #resumeChecked = -1;
  #noticeTimer: ReturnType<typeof setTimeout> | undefined;

  constructor(
    readonly hub: Hub,
    private readonly preferences: DevicePreferences,
    radio = new LocalPlayback(),
    private readonly storage = browserStorage(),
  ) {
    const state = readBrowserState(storage);
    const device = deviceSettings(preferences.layers.get().device);
    this.tracks = new JukeboxTracks(
      hub,
      () => this.playback.get(),
      () => this.#publish(),
    );
    // The desktop IPC transport does not expose a streaming media origin.
    this.output = new Value(hub.transport.kind === "browser" ? (device.output ?? "host") : "host");
    this.notices = new Value(state.notices);
    this.#playing = state.playing === true;
    this.selection = new Value<StationSelection | undefined>(device.station);
    this.muted.set(device.muted ?? false);
    this.hidden.set(device.hidden);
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
    this.#local = new LocalOutput(
      hub,
      radio,
      {
        output: this.output,
        catalog: this.catalog,
        selection: this.selection,
        hidden: this.hidden,
        error: this.error,
        select: (selection) => this.#select(selection),
        supersede: () => this.#supersede(),
        publish: () => this.#publish(),
        playStation: (station, stream) => this.playStation(station, stream),
      },
      device.volume ?? DEFAULT_VOLUME,
    );
    this.catalog.value.subscribe((stations) => {
      // Keep the saved selection so it plays again once the station returns.
      if (
        stations &&
        this.output.get() === "local" &&
        this.#local.active() &&
        !this.#local.spotify() &&
        !this.#local.station()
      ) {
        this.#local.stop();
        this.error.set("The selected radio stream is no longer in the catalog.");
      }
      this.#publish();
    });
    hub.on("audio", (state) => {
      if (!state.requestId && !state.stopAck) this.shared.publish(state);
    });
    this.shared.value.subscribe((state) => {
      this.#followShared(state);
      this.#publish();
    });
    radio.state.subscribe(() => this.#publish());
    hub.capabilities.subscribe(() => {
      this.#followShared(this.shared.value.get());
      this.#publish();
    });
    hub.status.subscribe((status) => {
      if (status.kind === "connected") {
        this.#followShared(this.shared.value.get());
        this.#publish();
        return;
      }
      this.tracks.cancelRecognition();
      this.#supersede();
      this.shared.publish(null);
      this.#local.stop();
    });
    preferences.layers.subscribe(({ device }) => this.#applyDevice(device));
    this.shared.retain();
    this.catalog.retain();
    this.#publish();
  }

  /**
   * Desktop app: remember whether the server player is playing, and play again once
   * per connection when the first state after a reload, restart or daemon restart
   * finds it stopped. Browsers do not resume: their playback needs a gesture.
   */
  #followShared(state: AudioState | null | undefined): void {
    if (this.hub.transport.kind !== "tauri" || !state || !this.hub.connected) return;
    // The state and the capabilities arrive in either order after a connect.
    if (!this.hub.capabilities.get()?.audioPlayback) return;
    const active = !!state.active;
    if (this.#resumeChecked !== this.hub.generation) {
      this.#resumeChecked = this.hub.generation;
      if (this.#playing && !active && !this.muted.get()) {
        this.play();
        return;
      }
    }
    if (active !== this.#playing) {
      this.#playing = active;
      this.#save();
    }
  }

  closeLocal(): void {
    this.#local.stop();
  }

  /** Device preferences changed, here or on another client of this device. */
  #applyDevice(device: Readonly<Record<string, unknown>>): void {
    const saved = deviceSettings(device);
    this.hidden.set(saved.hidden);
    if (saved.output) this.setOutput(saved.output);
    if (saved.volume !== undefined && saved.volume !== this.#local.volume) {
      this.#local.setVolume(saved.volume);
      this.#publish();
    }
    // Another device's choice applies here only while this one is not playing.
    if (saved.stationSaved && saved.station?.station !== this.selection.get()?.station && !this.#local.active()) {
      this.selection.set(saved.station);
      this.#publish();
    }
    if (saved.muted !== undefined) this.muted.set(saved.muted);
  }

  /** Choose this device's station and remember it; unset is the OST station, saved as `ost`. */
  #select(selection: StationSelection | undefined): void {
    this.selection.set(selection);
    this.preferences.set("device", "radio", selection ? sourceKey(selection) : "ost");
  }

  #setMuted(value: boolean): void {
    this.muted.set(value);
    this.preferences.set("device", "radioMute", value);
  }

  /** Show or hide a source in the station choices. */
  setHidden(source: string, hidden: boolean): void {
    const others = this.hidden.get().filter((id) => id !== source);
    const next = hidden ? [...others, source] : others;
    if (next.length) this.preferences.set("device", "radioHiddenSources", next);
    else this.preferences.reset("device", "radioHiddenSources");
  }

  mute(value: boolean): void {
    if (value === this.muted.get()) return;
    this.#setMuted(value);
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

  /** Previous, next or shuffle: shared transport on the server; tracks or visible stations here. */
  #navigate(direction: Direction): void {
    // Spotify apps choose what librespot plays.
    if (this.#local.spotify()) return;
    if (this.output.get() === "host") {
      if (this.shared.value.get()?.selection?.ncspot) return;
      this.#send({ change: { case: "transport", value: direction }, hiddenSources: [...this.hidden.get()] });
      return;
    }
    const next = this.#local.step(direction);
    if (next) this.playStation(next.station, next.stream);
  }

  setOutput(output: Output): void {
    if (this.output.get() === output || (output === "local" && this.hub.transport.kind !== "browser")) return;
    this.#supersede();
    this.#lastTitle = "";
    this.#local.stop();
    this.output.set(output);
    this.preferences.set("device", "radioOutput", output);
    this.#publish();
  }

  /** Back to the daemon's shared player, the default output. */
  resetOutput(): void {
    this.setOutput("host");
    this.preferences.reset("device", "radioOutput");
  }

  /** Unmute and forget the choice. */
  resetMute(): void {
    this.mute(false);
    this.preferences.reset("device", "radioMute");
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
    this.#setMuted(false);
    this.openingSpotify.set(true);
    try {
      const reply = await this.hub.call("librespot", "POST");
      if (!current()) return;
      if (!reply.ok || !reply.session) throw new Error("The daemon did not start the Spotify device.");
      this.spotifyDevice.set(reply.session);
      this.#select({ station: SPOTIFY_STATION, stream: "librespot" });
      this.#local.playSpotify();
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

  playStation(station: string, stream: string): void {
    this.#setMuted(false);
    if (this.output.get() === "host") {
      this.#send({ change: { case: "selection", value: { station, stream } }, keepVolume: true });
      return;
    }
    this.#local.playStation(station, stream);
  }

  /** Select and start the OST station. */
  pickOst(): void {
    this.#setMuted(false);
    if (this.output.get() === "host") {
      this.#transport("ost");
      return;
    }
    const ost = this.#local.ostSource();
    if (ost) this.playStation(ost.station, ost.stream);
    else this.error.set("The OST station is not in the jukebox catalog.");
  }

  toggle(): void {
    if (["starting", "playing"].includes(this.playback.get().phase)) this.pause();
    else this.play();
  }

  play(): void {
    this.#setMuted(false);
    if (this.output.get() === "host") this.#transport("play");
    else this.#local.playSelection();
  }

  pause(): void {
    if (this.output.get() === "host") this.#transport("pause");
    else this.#local.stop();
  }

  setVolume(volume: number): void {
    if (!Number.isFinite(volume)) return;
    volume = Math.max(0, Math.min(1, volume));
    if (this.output.get() === "host") {
      this.#send({ volume });
    } else {
      this.#local.setVolume(volume);
      this.preferences.set("device", "radioVolume", volume);
      this.#publish();
    }
  }

  /** The output's default volume: full for the shared player, the device default here. */
  defaultVolume(): number {
    return this.output.get() === "host" ? 1 : DEFAULT_VOLUME;
  }

  resetVolume(): void {
    this.setVolume(this.defaultVolume());
    if (this.output.get() === "local") this.preferences.reset("device", "radioVolume");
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

  /** The source this client shows as selected: `spotify`, `station:stream`, or empty. */
  currentSource(): string {
    if (this.output.get() === "local") {
      if (this.#local.spotify()) return "spotify";
      const source = this.#local.source();
      return source ? sourceKey(source) : "";
    }
    const selection = this.shared.value.get()?.selection;
    if (selection?.ncspot) return "spotify";
    return selection?.station ? `${selection.station}:${selection.stream ?? ""}` : "";
  }

  #stationName(id?: string): string {
    return this.catalog.value.get()?.find((station) => station.id === id)?.metadata?.name || id || "";
  }

  /** Artist and title: recognized values first, then the station's title regex. */
  #describe(source: PlaybackSource, recognized: { artist: string; title: string } | undefined): Playback {
    const { base, raw, spotify, station } = source;
    const entry = this.catalog.value.get()?.find(({ id }) => id === station?.station);
    const playlist = !!entry?.streams.find(({ key }) => key === station?.stream)?.playlist;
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

  /** What the chosen output plays now, before titles are formatted. */
  #source(): PlaybackSource {
    if (this.output.get() === "host") {
      const state = this.shared.value.get();
      const selection = state?.selection;
      const spotify = !!selection?.ncspot;
      return {
        base: {
          phase: state?.playing ? "playing" : state?.active ? "starting" : state?.error ? "error" : "idle",
          label: spotify ? "Spotify" : this.#stationName(selection?.station),
          volume: state?.volume ?? DEFAULT_VOLUME,
          error: state?.error,
        },
        raw: state?.title?.trim() ?? "",
        spotify,
        station: selection?.station ? { station: selection.station, stream: selection.stream ?? "" } : undefined,
      };
    }
    const state = this.#local.radio.state.get();
    const spotify = this.#local.spotify();
    const station = spotify ? undefined : this.#local.source();
    return {
      base: {
        phase: state.phase,
        label: spotify ? "Spotify" : this.#stationName(station?.station),
        volume: this.#local.volume,
        error: state.phase === "error" ? state.message : undefined,
      },
      raw: state.phase === "playing" ? state.title : "",
      spotify,
      station,
    };
  }

  #publish(): void {
    const caps = this.hub.capabilities.get();
    // Local output always has the soundtrack; stations additionally need the relay.
    const available = this.output.get() === "host" ? caps?.audioPlayback : true;
    this.canPlay.set(this.hub.connected && !!available);
    const source = this.#source();
    // A recognition result belongs to one track.
    const track =
      source.base.phase === "playing"
        ? JSON.stringify([source.spotify, source.station?.station ?? "", source.raw])
        : "";
    const playback = this.#describe(source, this.tracks.follow(track));
    this.playback.set(playback);
    const title = playback.phase === "playing" ? playback.title : "";
    if (title && title !== this.#lastTitle && this.notices.get()) {
      this.notice.set(title);
      clearTimeout(this.#noticeTimer);
      this.#noticeTimer = setTimeout(() => this.notice.set(""), 5000);
    }
    this.#lastTitle = title;
  }

  #save(): void {
    try {
      this.storage?.setItem(
        BROWSER_STATE,
        JSON.stringify({ notices: this.notices.get(), playing: this.#playing } satisfies BrowserState),
      );
    } catch {
      // Playback remains usable with browser storage disabled.
    }
  }
}
