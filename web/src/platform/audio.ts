//! One HTML audio decoder per local playback attempt through the daemon's radio relay,
//! with its title poll. A playlist stream (the OST) plays one entry per attempt, and
//! Spotify (librespot's relayed passthrough) one track per attempt.
//! Never reuse a decoder across URLs: media events do not identify their original src.

import { Value } from "../hub/value";
import { media } from "../protocol/gen/routes";
import { daemonPath } from "../transport/daemonPath";

export interface LocalMedia {
  readonly station: string;
  /** The requested stream first, then fallbacks for browsers that can't decode it. */
  readonly streams: readonly string[];
  /** For a playlist stream: the entry to play. The relay wraps past the end. */
  readonly entry?: number;
  /** Spotify: the identity the daemon hands each next track to. */
  readonly follow?: string;
}

/** The URL of a relay route (`media.*`) with its query: the daemon's, unless replaced. */
export type RelayUrl = (route: string, query: URLSearchParams) => string;
const daemonRelay: RelayUrl = (route, query) => daemonPath(route) + "?" + query;

/** The pseudo-station for Spotify on this device; its tracks come from librespot. */
export const SPOTIFY_STATION = "spotify";
/** How long to wait before asking again while no Spotify track plays. */
const SPOTIFY_RETRY_MS = 1000;
/** Pauses before reconnecting a radio stream that dropped; one entry per attempt. */
const RECONNECT_MS = [1000, 2000, 5000, 5000, 5000] as const;
/** Playing this long proves the connection again and restores the reconnect budget. */
const STABLE_MS = 30_000;

export type PlaybackState =
  | { phase: "idle" | "starting" | "gesture" }
  | { phase: "playing"; title: string }
  | { phase: "error"; message: string };

interface Attempt {
  readonly audio: HTMLAudioElement;
  readonly cancel: AbortController;
  readonly listener: string;
  timer?: ReturnType<typeof setTimeout>;
  stable?: ReturnType<typeof setTimeout>;
  playing?: boolean;
}

export class LocalPlayback {
  readonly state = new Value<PlaybackState>({ phase: "idle" });
  #attempt: Attempt | undefined;
  /** A pending Spotify retry or radio reconnect; any new play or stop supersedes it. */
  #retry: ReturnType<typeof setTimeout> | undefined;
  /** Reconnects spent since the user's play or the last stable stretch of playback. */
  #reconnects = 0;
  #volume = 0.5;

  constructor(
    private readonly makeAudio = () => new Audio(),
    // A wrapper: `fetch` called as this object's method throws "Illegal invocation".
    private readonly fetchTitle: typeof fetch = (input, init) => fetch(input, init),
    private readonly listenerId = (): string => crypto.randomUUID(),
    private readonly relay: RelayUrl = daemonRelay,
  ) {}

  setVolume(volume: number): void {
    this.#volume = volume;
    if (this.#attempt) this.#attempt.audio.volume = volume;
  }

  /** Start `source`, retiring any earlier attempt. `ended` runs when a playlist entry finishes. */
  play(source: LocalMedia, ended?: () => void): void {
    this.#release();
    this.#reconnects = 0;
    this.#start(source, source.streams, ended);
  }

  stop(): void {
    this.#release();
    this.state.set({ phase: "idle" });
  }

  /** `reconnecting`: this attempt replaces one that dropped, so the stream already decoded here. */
  #start(
    source: LocalMedia,
    [stream, ...fallbacks]: readonly string[],
    ended?: () => void,
    reconnecting = false,
  ): void {
    if (!stream) {
      this.state.set({ phase: "error", message: "This station has no playable streams." });
      return;
    }
    const spotify = source.follow !== undefined;
    const playlist = source.entry !== undefined || spotify;
    const audio = this.makeAudio();
    const run: Attempt = { audio, cancel: new AbortController(), listener: this.listenerId() };
    this.#attempt = run;
    audio.preload = "none";
    audio.volume = this.#volume;
    this.state.set({ phase: "starting" });

    const fail = (message: string, unsupported = false) => {
      if (this.#attempt !== run) return;
      this.#release();
      if (unsupported && fallbacks.length) this.#start(source, fallbacks, ended);
      else this.state.set({ phase: "error", message });
    };
    // A network drop, a relay or upstream close, or a stalled stream ends the response; the
    // relay keeps no session, so reopen the same media (a playlist's same entry) after a pause.
    const reconnect = (message: string) => {
      if (this.#attempt !== run) return;
      const delay = RECONNECT_MS[this.#reconnects];
      if (spotify || delay === undefined) {
        fail(message);
        return;
      }
      this.#release();
      this.#reconnects++;
      this.state.set({ phase: "starting" });
      this.#retry = setTimeout(() => {
        this.#retry = undefined;
        this.#start(source, [stream, ...fallbacks], ended, true);
      }, delay);
    };
    // The relay answers 502 while the upstream is still down, which the element reports like an
    // undecodable source. A stream that already played here is not a format problem: keep waiting.
    const retrying = () => reconnecting && !run.playing;
    const unsupported = "This browser could not decode the selected station.";
    const options = { signal: run.cancel.signal };
    audio.addEventListener(
      "error",
      () => {
        // The daemon answers 204 while no track plays: keep waiting for one.
        if (spotify && audio.error?.code === 4 && ended) {
          if (this.#attempt !== run) return;
          this.#release();
          this.state.set({ phase: "starting" });
          this.#retry = setTimeout(() => {
            this.#retry = undefined;
            ended();
          }, SPOTIFY_RETRY_MS);
          return;
        }
        const format = audio.error?.code === 3 || audio.error?.code === 4;
        if (audio.error?.code === 2 || (format && retrying()))
          reconnect("Radio stream unavailable. Press Play to retry.");
        else if (format) fail(unsupported, true);
        else fail("Radio stream unavailable. Press Play to retry.");
      },
      options,
    );
    audio.addEventListener(
      "ended",
      () => {
        if (this.#attempt !== run) return;
        if (!playlist || !ended) {
          reconnect("The live stream ended. Press Play to reconnect.");
          return;
        }
        this.#release();
        this.state.set({ phase: "starting" });
        ended();
      },
      options,
    );
    audio.addEventListener(
      "pause",
      () => {
        // The OS can pause playback independently of the jukebox controls.
        if (!audio.ended) fail("Playback paused. Press Play to resume.");
      },
      options,
    );

    if (spotify) {
      audio.src = this.relay(
        media.spotifyRelay,
        new URLSearchParams({ listener: run.listener, follow: source.follow! }),
      );
    } else {
      const query = new URLSearchParams({ station: source.station, stream, listener: run.listener });
      if (playlist) query.set("entry", String(source.entry));
      audio.src = this.relay(media.radioRelay, query);
    }
    void audio.play().then(
      () => {
        if (this.#attempt !== run) return;
        run.playing = true;
        this.state.set({ phase: "playing", title: "" });
        run.stable = setTimeout(() => {
          if (this.#attempt === run) this.#reconnects = 0;
        }, STABLE_MS);
        void this.#pollTitle(run, spotify ? media.spotifyRelayTitle : media.radioRelayTitle);
      },
      (error: unknown) => {
        if (this.#attempt !== run) return;
        const name = error instanceof Error ? error.name : "";
        if (name === "NotAllowedError") {
          this.#release();
          this.state.set({ phase: "gesture" });
        } else if (retrying()) {
          reconnect("Radio playback failed. Press Play to retry.");
        } else {
          const format = name === "NotSupportedError";
          fail(format ? unsupported : "Radio playback failed. Press Play to retry.", format);
        }
      },
    );
  }

  async #pollTitle(run: Attempt, route: string): Promise<void> {
    try {
      const path = this.relay(route, new URLSearchParams({ listener: run.listener }));
      const response = await this.fetchTitle(path, {
        signal: run.cancel.signal,
        credentials: "same-origin",
        cache: "no-store",
        redirect: "error",
      });
      if (response.ok) {
        const { title } = (await response.json()) as { title?: unknown };
        const next = typeof title === "string" ? title.trim() : "";
        const current = this.state.get();
        if (this.#attempt === run && current.phase === "playing" && current.title !== next) {
          this.state.set({ phase: "playing", title: next });
        }
      }
    } catch {
      // Metadata is optional. A stalled or canceled reply must not affect playback.
    }
    if (this.#attempt === run) run.timer = setTimeout(() => void this.#pollTitle(run, route), 3000);
  }

  #release(): void {
    clearTimeout(this.#retry);
    this.#retry = undefined;
    const run = this.#attempt;
    if (!run) return;
    this.#attempt = undefined;
    run.cancel.abort();
    clearTimeout(run.timer);
    clearTimeout(run.stable);
    run.audio.pause();
    run.audio.removeAttribute("src");
    run.audio.load(); // Abort the media request and release the browser's encoded buffers.
  }
}
