//! Bounded input-to-frame measurements, joined by the daemon's input trace ID.
//! Client and daemon durations use their own monotonic clocks.

import type { Frame } from "./frames";

interface Sample {
  readonly clientMs: number;
  readonly daemonMs: number;
  readonly tmuxMs: number;
}

interface Dispatch {
  readonly name: string;
  readonly at: number;
}

interface Acknowledgment extends Dispatch {
  readonly seq: bigint;
  readonly daemonMs: number;
  readonly tmuxMs: number;
}

const LIMIT = 512;
const MAX_AGE_MS = 10_000;

export class TerminalLatency {
  readonly #pending = new Map<string, Dispatch>();
  readonly #ready = new Map<string, Acknowledgment>();
  readonly #samples: Sample[] = [];
  #expired = 0;
  enabled = false;

  start(name: string, now = performance.now()): string | undefined {
    if (!this.enabled) return;
    if (this.#pending.size >= LIMIT) {
      this.#pending.delete(this.#pending.keys().next().value!);
      this.#expired++;
    }
    const id = Array.from(crypto.getRandomValues(new Uint8Array(16)), (byte) =>
      byte.toString(16).padStart(2, "0"),
    ).join("");
    this.#pending.set(id, { name, at: now });
    return id;
  }

  cancel(id: string | undefined): void {
    if (id && this.#pending.delete(id)) this.#expired++;
  }

  reset(name: string): void {
    for (const [id, input] of this.#pending) if (input.name === name) this.cancel(id);
    for (const [id, ack] of this.#ready) {
      if (ack.name !== name) continue;
      this.#ready.delete(id);
      this.#expired++;
    }
  }

  receive(frame: Frame): void {
    for (const timing of frame.inputTimings) {
      const start = this.#pending.get(timing.id);
      if (!start || start.name !== frame.name) continue;
      this.#pending.delete(timing.id);
      if (this.#ready.size >= LIMIT) {
        this.#ready.delete(this.#ready.keys().next().value!);
        this.#expired++;
      }
      this.#ready.set(timing.id, {
        ...start,
        seq: frame.seq,
        daemonMs: Number(timing.sendUs - timing.receivedUs) / 1000,
        tmuxMs: Number(timing.tmuxDoneUs - timing.tmuxUs) / 1000,
      });
    }
  }

  paint(frame: Frame, now = performance.now()): void {
    for (const [id, timing] of this.#ready) {
      if (timing.name !== frame.name || timing.seq > frame.seq) continue;
      this.#ready.delete(id);
      if (now - timing.at > MAX_AGE_MS) {
        this.#expired++;
        continue;
      }
      if (this.#samples.length >= LIMIT) this.#samples.shift();
      this.#samples.push({ clientMs: now - timing.at, daemonMs: timing.daemonMs, tmuxMs: timing.tmuxMs });
    }
  }

  /** Includes unacknowledged and unpainted observations that exceeded the window. */
  report(now = performance.now()) {
    for (const [id, input] of this.#pending) if (now - input.at > MAX_AGE_MS) this.cancel(id);
    for (const [id, timing] of this.#ready) {
      if (now - timing.at <= MAX_AGE_MS) continue;
      this.#ready.delete(id);
      this.#expired++;
    }
    const percentile = (key: keyof Sample, p: number) => {
      const sorted = this.#samples.map((sample) => sample[key]).sort((a, b) => a - b);
      return sorted[Math.ceil(sorted.length * p) - 1] ?? null;
    };
    return {
      samples: this.#samples.length,
      pending: this.#pending.size + this.#ready.size,
      expired: this.#expired,
      clientMs: { p50: percentile("clientMs", 0.5), p95: percentile("clientMs", 0.95) },
      daemonMs: { p50: percentile("daemonMs", 0.5), p95: percentile("daemonMs", 0.95) },
      tmuxMs: { p50: percentile("tmuxMs", 0.5), p95: percentile("tmuxMs", 0.95) },
    };
  }

  clear(): void {
    this.#pending.clear();
    this.#ready.clear();
    this.#samples.length = 0;
    this.#expired = 0;
  }
}

export const terminalLatency = new TerminalLatency();
