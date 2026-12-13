//! Time and network signals the hub's connection watchdog reads.
//!
//! A WebSocket counts as open until a write fails, and an idle client never writes. After
//! a network change or a sleep the socket can stay "open" with a dead path behind it, so
//! the hub watches received traffic instead. The daemon sends a heartbeat on an otherwise
//! idle socket (`Heartbeat`), so silence means the path is gone.

export interface Liveness {
  /** Wall-clock milliseconds: time asleep counts as silence. */
  now(): number;
  /** Call `tick` every `ms` until the returned function is called. */
  every(ms: number, tick: () => void): () => void;
  /** The device's network came back; an open socket may belong to the old path. */
  onOnline(listener: () => void): () => void;
}

export const browserLiveness: Liveness = {
  now: () => Date.now(),
  every(ms, tick) {
    const timer = globalThis.setInterval(tick, ms);
    return () => globalThis.clearInterval(timer);
  },
  onOnline(listener) {
    if (typeof globalThis.addEventListener !== "function") return () => {};
    globalThis.addEventListener("online", listener);
    return () => globalThis.removeEventListener("online", listener);
  },
};

export class ManualLiveness implements Liveness {
  time = 0;
  readonly #ticks = new Set<() => void>();
  readonly #online = new Set<() => void>();

  now(): number {
    return this.time;
  }

  every(_ms: number, tick: () => void): () => void {
    this.#ticks.add(tick);
    return () => this.#ticks.delete(tick);
  }

  onOnline(listener: () => void): () => void {
    this.#online.add(listener);
    return () => this.#online.delete(listener);
  }

  get watching(): number {
    return this.#ticks.size;
  }

  /** Move the clock on, then run every tick once. */
  advance(ms: number): void {
    this.time += ms;
    for (const tick of [...this.#ticks]) tick();
  }

  online(): void {
    for (const listener of [...this.#online]) listener();
  }
}
