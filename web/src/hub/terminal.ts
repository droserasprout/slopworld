//! One terminal subscription: live frames, a pinned history view, and ordered
//! terminal input. The hub owns socket and session identity.

import type { ClientPayload } from "../protocol/wire";
import type { Frame } from "../terminal/frames";
import { terminalLatency } from "../terminal/latency";
import type { HubClock } from "./hub";
import { Value } from "./value";

export interface TerminalSize {
  readonly cols: number;
  readonly rows: number;
}

export type MouseAction = "press" | "release" | "drag" | "wheelup" | "wheeldown";

const HISTORY_TIMEOUT_MS = 1500;
let nextRequestId = 0n;

export class TerminalFeed {
  readonly live = new Value<Frame | null>(null);
  readonly history = new Value<Frame | null>(null);
  readonly reset = new Value(0);

  #refs = 0;
  #size: TerminalSize | null = null;
  #sentSize: TerminalSize | null = null;
  #historyOff = 0;
  #clientLimit = 0;
  #historyRevision = 0;
  #pending: { id: bigint; off: number; revision: number; timer: unknown } | null = null;
  #runId: bigint | undefined;
  #freshScreen = false;

  constructor(
    readonly name: string,
    private readonly send: (payload: ClientPayload) => boolean,
    private readonly clock: HubClock,
    private readonly scrollbackLimit: () => number | undefined,
  ) {}

  retain(): void {
    this.#refs++;
  }

  release(): number {
    return --this.#refs;
  }

  get runId(): bigint | undefined {
    return this.#runId;
  }

  setRun(runId: bigint | undefined): void {
    if (this.#runId === runId) return;
    const knownRun = this.#runId !== undefined;
    this.#runId = runId;
    if (knownRun) this.connectionReset(false);
  }

  connectionReset(keepLive = true): void {
    this.#cancelScroll();
    this.#freshScreen = false;
    terminalLatency.reset(this.name);
    this.#sentSize = null;
    this.#historyOff = 0;
    this.reset.set(this.reset.get() + 1);
    this.history.set(null);
    if (!keepLive) this.live.set(null);
  }

  receive(frame: Frame): void {
    if (frame.off === 0 && frame.requestId === 0n) {
      this.#receiveLive(frame);
      return;
    }

    const pending = this.#pending;
    const live = this.live.get();
    if (!pending || pending.id !== frame.requestId || !live) return;
    this.#cancelScroll();
    if (!this.#historyOff) return;
    if (pending.revision !== this.#historyRevision || pending.off !== this.#historyOff) {
      this.#requestHistory();
      return;
    }
    if (!frame.off || live.altScreen || frame.cols !== live.cols || frame.rows !== live.rows) {
      this.followLive();
      return;
    }
    // An earlier capture can be translated only while the extent still counts
    // growth. Once history wraps, equal extents cannot locate an older snapshot.
    const growth = Math.max(0, live.history - frame.history);
    const limit = this.scrollbackLimit();
    const wrapped = limit !== undefined && frame.history >= limit && frame.seq < live.seq;
    if (!wrapped) {
      this.#historyOff = Math.min(live.history, frame.off + growth);
      if (this.#clientLimit && this.#historyOff > this.#clientLimit) {
        this.scrollBy(this.#clientLimit - this.#historyOff);
      } else {
        this.history.set({ ...frame, off: this.#historyOff });
      }
      return;
    }
    this.#requestHistory();
  }

  #receiveLive(frame: Frame): void {
    const previous = this.live.get();
    const pinned = this.history.get();
    const resetHistory = previous && (
      frame.history < previous.history || frame.altScreen !== previous.altScreen ||
      frame.cols !== previous.cols || frame.rows !== previous.rows
    );
    if (resetHistory) this.followLive();
    terminalLatency.receive(frame);
    this.#freshScreen = true;
    this.live.set(frame);
    if (!resetHistory && pinned && previous && frame.history > previous.history) {
      const growth = frame.history - previous.history;
      this.#historyOff = Math.min(frame.history, this.#historyOff + growth);
      if (this.#clientLimit && this.#historyOff > this.#clientLimit) {
        this.scrollBy(this.#clientLimit - this.#historyOff);
      } else {
        this.history.set({ ...pinned, off: Math.min(frame.history, pinned.off + growth) });
      }
    }
  }

  resize(size: TerminalSize): void {
    this.#size = size;
    this.flushSize();
  }

  flushSize(): void {
    const size = this.#size;
    if (!size || this.#historyOff || (size.cols === this.#sentSize?.cols && size.rows === this.#sentSize.rows)) return;
    if (this.send({ case: "resize", value: { name: this.name, ...size } })) this.#sentSize = size;
  }

  keys(keys: string[], literal: boolean): void {
    if (!keys.length) return;
    this.followLive();
    const traceId = terminalLatency.start(this.name);
    if (!this.send({ case: "keys", value: { name: this.name, keys, literal, traceId, runId: this.#runId } })) {
      terminalLatency.cancel(traceId);
    }
  }

  paste(text: string): void {
    if (!text) return;
    this.followLive();
    const traceId = terminalLatency.start(this.name);
    if (!this.send({ case: "paste", value: { name: this.name, text, traceId, runId: this.#runId } })) {
      terminalLatency.cancel(traceId);
    }
  }

  pasteImage(imageData: Uint8Array): void {
    if (!imageData.length || !this.#runId) return;
    this.followLive();
    this.send({ case: "paste", value: { name: this.name, imageData, runId: this.#runId } });
  }

  mouse(action: MouseAction, col: number, row: number, button = 0, count = 1): boolean {
    return this.#freshScreen && this.send({ case: "mouse", value: { name: this.name, action, button, col, row, count } });
  }

  setClientScrollbackLimit(lines: number): void {
    this.#clientLimit = lines;
    if (lines > 0 && this.#historyOff > lines) this.scrollBy(lines - this.#historyOff);
  }

  /** Positive values scroll back. Only one request is in flight per feed. */
  scrollBy(delta: number): void {
    const live = this.live.get();
    if (!this.#freshScreen || !live || live.altScreen) return;
    const limit = this.#clientLimit ? Math.min(live.history, this.#clientLimit) : live.history;
    const off = Math.max(0, Math.min(limit, this.#historyOff + delta));
    if (off === this.#historyOff) return;
    if (off === 0) {
      this.followLive();
      return;
    }
    this.#historyOff = off;
    this.#requestHistory();
  }

  #requestHistory(): void {
    if (this.#pending || !this.#historyOff) return;
    const requestId = ++nextRequestId;
    const off = this.#historyOff;
    const revision = this.#historyRevision;
    if (!this.send({ case: "scroll", value: { name: this.name, off, requestId } })) {
      this.followLive();
      return;
    }
    const timer = this.clock.setTimeout(() => {
      if (this.#pending?.id !== requestId) return;
      this.#pending = null;
      if (this.#historyOff && (this.#historyOff !== off || revision !== this.#historyRevision)) this.#requestHistory();
      else {
        this.#historyOff = this.history.get()?.off ?? 0;
        if (!this.#historyOff) this.flushSize();
      }
    }, HISTORY_TIMEOUT_MS);
    this.#pending = { id: requestId, off, revision, timer };
  }

  #cancelScroll(): void {
    if (this.#pending) this.clock.clearTimeout(this.#pending.timer);
    this.#pending = null;
  }

  followLive(): void {
    if (!this.#historyOff) return;
    this.#historyRevision++;
    this.#historyOff = 0;
    this.history.set(null);
    this.flushSize();
  }

  get historyOff(): number {
    return this.#historyOff;
  }
}
