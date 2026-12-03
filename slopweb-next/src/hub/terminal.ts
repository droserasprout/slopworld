//! One terminal subscription: the latest live frame, an optional history view, and
//! the input operations for that session. The hub owns the subscription lifetime.

import type { ClientPayload } from "../protocol/wire";
import type { Frame } from "../terminal/frames";
import { Value } from "./value";

export interface TerminalSize {
  readonly cols: number;
  readonly rows: number;
}

export class TerminalFeed {
  /** Latest complete live frame (`off == 0`). */
  readonly live = new Value<Frame | null>(null);
  /** History frame being viewed, or null when following the live screen. */
  readonly history = new Value<Frame | null>(null);

  #refs = 0;
  #size: TerminalSize | null = null;
  #historyOff = 0;
  #requestId = 0n;

  constructor(
    readonly name: string,
    private readonly send: (payload: ClientPayload) => boolean,
  ) {}

  retain(): void {
    this.#refs++;
  }

  release(): number {
    return --this.#refs;
  }

  get requestedSize(): TerminalSize | null {
    return this.#size;
  }

  /** A new socket starts with no frames; keep the last ones on screen until it answers. */
  connectionReset(): void {
    this.#historyOff = 0;
    this.history.set(null);
  }

  receive(frame: Frame): void {
    if (frame.off === 0 && frame.requestId === 0n) {
      this.live.set(frame);
      return;
    }
    // History replies: only the latest request matters, and only while still scrolled.
    if (frame.requestId === this.#requestId && this.#historyOff > 0) this.history.set(frame);
  }

  // ---- input -------------------------------------------------------------------

  resize(size: TerminalSize): void {
    if (this.#size && this.#size.cols === size.cols && this.#size.rows === size.rows) return;
    this.#size = size;
    this.send({ case: "resize", value: { name: this.name, cols: size.cols, rows: size.rows } });
  }

  keys(keys: string[], literal: boolean): void {
    if (keys.length === 0) return;
    this.followLive();
    this.send({ case: "keys", value: { name: this.name, keys, literal } });
  }

  paste(text: string): void {
    if (!text) return;
    this.followLive();
    this.send({ case: "paste", value: { name: this.name, text } });
  }

  /** Scroll history by `delta` lines (positive scrolls back). */
  scrollBy(delta: number): void {
    const history = this.live.get()?.history ?? 0;
    const off = Math.max(0, Math.min(history, this.#historyOff + delta));
    if (off === this.#historyOff) return;
    this.#historyOff = off;
    if (off === 0) {
      this.history.set(null);
      return;
    }
    this.#requestId++;
    this.send({ case: "scroll", value: { name: this.name, off, requestId: this.#requestId } });
  }

  followLive(): void {
    if (this.#historyOff === 0) return;
    this.#historyOff = 0;
    this.history.set(null);
  }

  get historyOff(): number {
    return this.#historyOff;
  }
}
