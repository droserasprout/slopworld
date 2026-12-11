//! What the jukebox keeps about the song playing: likes, appended to the daemon's likes
//! document, and recognition, which applies only while the same track still plays.
//! `JukeboxService` owns playback and tells this owner which track plays.

import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import { Value } from "../../hub/value";
import type { JukeboxLike, JukeboxLikes } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { showNotice } from "../../ui/kit/notice";
import type { Playback } from "./jukebox";

export interface Recognition {
  running: boolean;
  error: string;
}

/** A recognized artist and title. */
export interface Recognized {
  artist: string;
  title: string;
}

/** The like timestamp: UTC to the second. */
export function likeStamp(date: Date): string {
  return date.toISOString().replace(/\.\d+Z$/, "Z");
}

export class JukeboxTracks {
  readonly likes: Resource<JukeboxLikes>;
  readonly recognition = new Value<Recognition>({ running: false, error: "" });
  /** The track a recognition result belongs to: source and raw title while playing. */
  #track = "";
  #recognized: (Recognized & { track: string }) | undefined;
  #recognizing: AbortController | undefined;

  /**
   * `playback` is what plays now; `recognized` republishes it after a result
   * arrives for the track still playing.
   */
  constructor(
    private readonly hub: Hub,
    private readonly playback: () => Playback,
    private readonly recognized: () => void,
  ) {
    this.likes = new Resource(hub, { load: (hub) => hub.call("jukeboxLikes", "GET") });
  }

  /** The playing track changed or stayed: a new one drops the old result and its error. */
  follow(track: string): Recognized | undefined {
    if (track !== this.#track) {
      this.#track = track;
      this.#recognized = undefined;
      this.recognition.set({ ...this.recognition.get(), error: "" });
    }
    return this.#recognized?.track === track ? this.#recognized : undefined;
  }

  /** Like what plays: one record, appended to the daemon's likes document. */
  async like(): Promise<void> {
    const playback = this.playback();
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

  /** Recognize the song on the daemon: it records the station and runs songrec. The
   * result applies only while the same track still plays. */
  async recognize(): Promise<void> {
    const playback = this.playback();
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
        this.recognized();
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
}
