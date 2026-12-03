//! Daemon connection coordinator.
//!
//! Owns the connection lifetime, its generation, catalog freshness and terminal
//! subscriptions. Transports own bytes and credentials; views own presentation.
//!
//! Ordering rules carried over from the RimWorld client:
//! - Every socket callback checks its generation, so a late result from a replaced
//!   connection cannot touch current state.
//! - Capabilities reset to unknown on reconnect.
//! - A catalog push supersedes any HTTP read that started before it.
//! - Row-delta baselines belong to one socket; a desynchronized delta closes it.

import type { Capabilities, Event, Health, ScreenView, SessionView } from "../protocol/gen/slopworld_pb";
import { api, decodeEvent, describeError, encodeClient, type ClientPayload } from "../protocol/wire";
import { DeltaError, LiveDeltas, toFrame } from "../terminal/frames";
import type { DaemonSocket, Transport } from "../transport/types";
import { TerminalFeed } from "./terminal";
import { Value } from "./value";

export type ConnectionStatus =
  | { kind: "connecting"; attempt: number }
  | { kind: "connected" }
  | { kind: "offline"; reason: string; retryInMs: number }
  | { kind: "stopped" };

export interface HubClock {
  setTimeout(callback: () => void, ms: number): unknown;
  clearTimeout(handle: unknown): void;
}

const browserClock: HubClock = {
  setTimeout: (callback, ms) => globalThis.setTimeout(callback, ms),
  clearTimeout: (handle) => globalThis.clearTimeout(handle as number),
};

const RETRY_MIN_MS = 500;
const RETRY_MAX_MS = 5000;

interface Live {
  readonly generation: number;
  readonly socket: DaemonSocket;
  readonly deltas: LiveDeltas;
}

export class Hub {
  readonly status = new Value<ConnectionStatus>({ kind: "stopped" });
  readonly sessions = new Value<readonly SessionView[]>([]);
  readonly capabilities = new Value<Capabilities | null>(null);
  readonly health = new Value<Health | null>(null);
  readonly lastError = new Value<string | null>(null);

  #generation = 0;
  #live: Live | null = null;
  #attempt = 0;
  #retry: unknown = null;
  #catalogRevision = 0;
  readonly #feeds = new Map<string, TerminalFeed>();

  constructor(
    readonly transport: Transport,
    readonly clock: HubClock = browserClock,
  ) {}

  // ---- lifecycle -------------------------------------------------------------

  start(): void {
    if (this.status.get().kind !== "stopped") return;
    void this.#connect();
  }

  stop(): void {
    this.#generation++;
    this.#cancelRetry();
    this.#live?.socket.close();
    this.#live = null;
    this.status.set({ kind: "stopped" });
  }

  /** Close the current socket and reconnect immediately, e.g. after a protocol error. */
  reconnect(reason: string): void {
    const live = this.#live;
    if (!live) return;
    live.socket.close();
    this.#lost(live.generation, reason, 0);
  }

  async #connect(): Promise<void> {
    const generation = ++this.#generation;
    this.#cancelRetry();
    this.#attempt++;
    this.status.set({ kind: "connecting", attempt: this.#attempt });
    this.capabilities.set(null);

    let socket: DaemonSocket;
    try {
      socket = await this.transport.connect({
        message: (bytes) => this.#receive(generation, bytes),
        closed: (reason) => this.#lost(generation, reason),
      });
    } catch (error) {
      this.#lost(generation, describeError(error));
      return;
    }
    if (generation !== this.#generation) {
      socket.close();
      return;
    }

    // Commit the connection, then restore everything that belongs to a socket.
    this.#live = { generation, socket, deltas: new LiveDeltas() };
    this.#attempt = 0;
    this.status.set({ kind: "connected" });
    for (const feed of this.#feeds.values()) {
      feed.connectionReset();
      this.#send({ case: "sub", value: { name: feed.name, rowDelta: true } });
      const size = feed.requestedSize;
      if (size) this.#send({ case: "resize", value: { name: feed.name, cols: size.cols, rows: size.rows } });
    }
    void this.refreshSessions(generation);
    void this.#refreshHealth(generation);
  }

  #lost(generation: number, reason: string, delayOverride?: number): void {
    if (generation !== this.#generation) return;
    this.#generation++;
    this.#live = null;
    this.capabilities.set(null);
    const retryInMs = delayOverride ?? Math.min(RETRY_MAX_MS, RETRY_MIN_MS * 2 ** Math.max(0, this.#attempt - 1));
    this.status.set({ kind: "offline", reason, retryInMs });
    this.#retry = this.clock.setTimeout(() => {
      this.#retry = null;
      void this.#connect();
    }, retryInMs);
  }

  #cancelRetry(): void {
    if (this.#retry !== null) this.clock.clearTimeout(this.#retry);
    this.#retry = null;
  }

  // ---- inbound ---------------------------------------------------------------

  #receive(generation: number, bytes: Uint8Array): void {
    const live = this.#live;
    if (!live || live.generation !== generation) return;
    let event: Event;
    try {
      event = decodeEvent(bytes);
    } catch (error) {
      this.reconnect(`undecodable event: ${describeError(error)}`);
      return;
    }
    const payload = event.payload;
    switch (payload.case) {
      case "capabilities":
        this.capabilities.set(payload.value);
        break;
      case "sessions":
        // A push is newer than any HTTP read already in flight.
        this.#catalogRevision++;
        this.sessions.set(payload.value.sessions);
        break;
      case "screen":
        this.#screen(live, payload.value);
        break;
      default:
        // Projects, library, usage, audio, jukebox and clipboard arrive later in the plan.
        break;
    }
  }

  #screen(live: Live, view: ScreenView): void {
    let lines: readonly string[];
    try {
      lines = live.deltas.expand(view);
    } catch (error) {
      if (error instanceof DeltaError) {
        this.reconnect(error.message);
        return;
      }
      throw error;
    }
    const feed = this.#feeds.get(view.name);
    if (!feed) return;
    feed.receive(toFrame(view, lines, feed.live.get() ?? undefined));
  }

  /** Authoritative catalog read. A push that lands meanwhile wins. */
  async refreshSessions(generation = this.#generation): Promise<void> {
    const revision = this.#catalogRevision;
    try {
      const reply = await api.sessions(this.transport);
      if (generation !== this.#generation || revision !== this.#catalogRevision) return;
      this.#catalogRevision++;
      this.sessions.set(reply.sessions);
    } catch (error) {
      if (generation === this.#generation) this.lastError.set(describeError(error));
    }
  }

  async #refreshHealth(generation: number): Promise<void> {
    try {
      const health = await api.health(this.transport);
      if (generation === this.#generation) this.health.set(health);
    } catch (error) {
      if (generation === this.#generation) this.lastError.set(describeError(error));
    }
  }

  // ---- terminals -------------------------------------------------------------

  /** Reference-counted terminal feed. Release it when the pane closes. */
  openTerminal(name: string): { feed: TerminalFeed; release: () => void } {
    let feed = this.#feeds.get(name);
    if (!feed) {
      feed = new TerminalFeed(name, (payload) => this.#send(payload));
      this.#feeds.set(name, feed);
      this.#send({ case: "sub", value: { name, rowDelta: true } });
    }
    feed.retain();
    const owned = feed;
    let released = false;
    return {
      feed: owned,
      release: () => {
        if (released) return;
        released = true;
        if (owned.release() > 0) return;
        this.#feeds.delete(name);
        this.#live?.deltas.forget(name);
        this.#send({ case: "unsub", value: { name } });
      },
    };
  }

  #send(payload: ClientPayload): boolean {
    const live = this.#live;
    if (!live) return false;
    live.socket.send(encodeClient(payload));
    return true;
  }
}
