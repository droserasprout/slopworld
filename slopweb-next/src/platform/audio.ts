//! One HTML audio decoder and ICY metadata poll per radio attempt.

import { Value } from "../hub/value";
import { media } from "../protocol/gen/routes";

export type RadioState =
  | { phase: "idle" | "starting" | "gesture" }
  | { phase: "playing"; title: string }
  | { phase: "error"; message: string };

interface Attempt {
  readonly audio: HTMLAudioElement;
  readonly cancel: AbortController;
  readonly listener: string;
  timer?: ReturnType<typeof setTimeout>;
}

export class RadioPlayback {
  readonly state = new Value<RadioState>({ phase: "idle" });
  #attempt: Attempt | undefined;
  #volume = 0.5;

  constructor(
    private readonly makeAudio = () => new Audio(),
    private readonly fetchTitle = globalThis.fetch,
    private readonly listenerId = (): string => crypto.randomUUID(),
  ) {}

  setVolume(volume: number): void {
    this.#volume = volume;
    if (this.#attempt) this.#attempt.audio.volume = volume;
  }

  play(station: string, streams: readonly string[]): void {
    this.#release();
    this.#start(station, streams);
  }

  stop(): void {
    this.#release();
    this.state.set({ phase: "idle" });
  }

  #start(station: string, [stream, ...fallbacks]: readonly string[]): void {
    if (!stream) {
      this.state.set({ phase: "error", message: "This station has no playable streams." });
      return;
    }
    const audio = this.makeAudio();
    const run = { audio, cancel: new AbortController(), listener: this.listenerId() };
    this.#attempt = run;
    audio.preload = "none";
    audio.volume = this.#volume;
    this.state.set({ phase: "starting" });

    const fail = (message: string, unsupported = false) => {
      if (this.#attempt !== run) return;
      this.#release();
      if (unsupported && fallbacks.length) this.#start(station, fallbacks);
      else this.state.set({ phase: "error", message });
    };
    const unsupported = "This browser could not decode the selected station.";
    const options = { signal: run.cancel.signal };
    audio.addEventListener("error", () => {
      const format = audio.error?.code === 3 || audio.error?.code === 4;
      fail(format ? unsupported : "Radio stream unavailable. Press Play to retry.", format);
    }, options);
    audio.addEventListener("ended", () => fail("The live stream ended. Press Play to reconnect."), options);
    audio.addEventListener("pause", () => {
      if (!audio.ended) fail("Playback paused. Press Play to resume.");
    }, options);

    audio.src = media.radioRelay + "?" + new URLSearchParams({ station, stream, listener: run.listener });
    void audio.play().then(() => {
      if (this.#attempt !== run) return;
      this.state.set({ phase: "playing", title: "" });
      void this.#pollTitle(run);
    }, (error: unknown) => {
      if (this.#attempt !== run) return;
      const name = error instanceof Error ? error.name : "";
      if (name === "NotAllowedError") {
        this.#release();
        this.state.set({ phase: "gesture" });
      } else {
        const format = name === "NotSupportedError";
        fail(format ? unsupported : "Radio playback failed. Press Play to retry.", format);
      }
    });
  }

  async #pollTitle(run: Attempt): Promise<void> {
    try {
      const path = media.radioRelayTitle + "?" + new URLSearchParams({ listener: run.listener });
      const response = await this.fetchTitle(path, {
        signal: run.cancel.signal,
        credentials: "same-origin",
        cache: "no-store",
        redirect: "error",
      });
      if (response.ok) {
        const { title } = await response.json() as { title?: unknown };
        const next = typeof title === "string" ? title.trim() : "";
        const current = this.state.get();
        if (this.#attempt === run && current.phase === "playing" && current.title !== next) {
          this.state.set({ phase: "playing", title: next });
        }
      }
    } catch {
      // Metadata is optional. A stalled or canceled reply must not affect playback.
    }
    if (this.#attempt === run) run.timer = setTimeout(() => void this.#pollTitle(run), 3000);
  }

  #release(): void {
    const run = this.#attempt;
    if (!run) return;
    this.#attempt = undefined;
    run.cancel.abort();
    clearTimeout(run.timer);
    run.audio.pause();
    run.audio.removeAttribute("src");
    run.audio.load();
  }
}
