//! Daemon connection coordinator.
//!
//! Owns the connection lifetime, its generation, the session catalog and terminal
//! subscriptions. Transports own bytes and credentials; views own presentation.
//!
//! Ordering rules:
//! - Every socket callback checks its generation, so a late result from a replaced
//!   connection cannot touch current state.
//! - Capabilities reset to unknown on reconnect.
//! - The session catalog has one owner, `sessions`. Every socket's first messages carry
//!   it and the daemon pushes it whole after each change, so it is applied directly; an
//!   HTTP read is only for a caller that needs one started after its own request.
//! - A catalog push supersedes any HTTP read that started before it.
//! - Messages that reach the attempt being connected before its socket commits are
//!   kept and replayed after the commit; a transport may deliver them that early.
//! - Row-delta baselines belong to one socket and follow its wire: every live frame
//!   updates its pane's baseline, open or not, so a delta already in flight across an
//!   unsub or a new run still applies. A desynchronized delta closes the socket.
//! - Protocol-error reconnects back off like lost sockets until a connection stays up.
//! - A feed is subscribed only while a pane shows it on a shown page. Hidden group tabs
//!   and background browser tabs unsubscribe, keeping the feed and its last screen;
//!   showing them again subscribes, and the daemon answers with a complete screen.

import { fromBinary } from "@bufbuild/protobuf";
import { writeClipboard } from "../platform/clipboard";
import { documentVisibility, type PageVisibility } from "../platform/pageVisibility";
import {
  type Capabilities,
  type Event,
  type Health,
  HealthSchema,
  type ScreenView,
  type SessionView,
} from "../protocol/gen/slopworld_pb";
import { type CallOptions, call, type ReplyOf, type RouteMethod, type RouteName } from "../protocol/rpc";
import { type ClientPayload, decodeEvent, describeError, encodeClient } from "../protocol/wire";
import { DeltaError, type Frame, LiveDeltas, toFrame } from "../terminal/frames";
import type { DaemonSocket, Transport } from "../transport/types";
import { type HistoryAnchor, type ScrollBudget, TerminalFeed } from "./terminal";
import { notify, Value } from "./value";

export type ConnectionStatus =
  | { kind: "connecting"; attempt: number }
  | { kind: "connected" }
  | { kind: "offline"; reason: string; retryInMs: number }
  | { kind: "stopped" };

export type EventCase = Exclude<Event["payload"]["case"], undefined>;
export type EventValue<C extends EventCase> = Extract<Event["payload"], { case: C }>["value"];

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
/** A connection up this long resets the retry backoff. */
const STABLE_MS = 10_000;
/** History captures the daemon queues per connection; it drops any beyond them. */
const SCROLLS_IN_FLIGHT = 4;
/** Closed terminals whose last screen is kept for reopening. */
const LAST_FRAMES = 32;

interface Live {
  readonly generation: number;
  readonly socket: DaemonSocket;
  readonly deltas: LiveDeltas;
  /**
   * Terminal input sent before this socket's first session list. A restarted daemon
   * numbers runs afresh and drops input naming the old run, so it waits for the new one.
   */
  held: ClientPayload[] | null;
}

export class Hub {
  readonly status = new Value<ConnectionStatus>({ kind: "stopped" });
  readonly sessions = new Value<readonly SessionView[]>([]);
  /** Whether `sessions` holds this endpoint's catalog yet. */
  readonly sessionsKnown = new Value(false);
  readonly capabilities = new Value<Capabilities | null>(null);
  readonly health = new Value<Health | null>(null);
  readonly endpointIdentity = new Value<number | undefined>(undefined);
  readonly terminalTitles = new Value<ReadonlyMap<string, string>>(new Map());
  readonly lastError = new Value<string | null>(null);

  #generation = 0;
  #live: Live | null = null;
  #attempt = 0;
  #retry: unknown = null;
  #stable: unknown = null;
  /** Messages for the attempt being connected that arrived before its commit. */
  #early: { generation: number; messages: Uint8Array[] } | null = null;
  #catalogRevision = 0;
  #scrollsInFlight = 0;
  readonly #feeds = new Map<string, TerminalFeed>();
  /** Open handles showing each feed. */
  readonly #shown = new Map<string, number>();
  /** Feeds that want frames: shown by a pane on a shown page. Only these are subscribed. */
  readonly #active = new Set<string>();
  readonly #lastFrames = new Map<string, Frame>();
  /** Reading positions of closed terminals, with the connection they belong to. */
  readonly #anchors = new Map<string, { generation: number; anchor: HistoryAnchor }>();
  readonly #eventListeners = new Map<EventCase, Set<(value: never) => void>>();
  readonly #connectListeners = new Set<(generation: number) => void>();

  constructor(
    readonly transport: Transport,
    readonly clock: HubClock = browserClock,
    /** Shared with services that poll only for a shown page. */
    readonly page: PageVisibility = documentVisibility,
  ) {
    // The hub lives as long as the page, so this listener is never removed.
    page.subscribe(() => {
      for (const name of [...this.#feeds.keys()]) this.#syncActivity(name);
    });
  }

  // ---- lifecycle -------------------------------------------------------------

  start(): void {
    if (this.status.get().kind !== "stopped") return;
    void this.#connect();
  }

  stop(): void {
    this.#generation++;
    this.#early = null;
    this.#cancelStable();
    this.#cancelRetry();
    if (this.#live) this.#discardHeld(this.#live);
    this.#live?.socket.close();
    this.#live = null;
    for (const feed of this.#feeds.values()) feed.connectionReset();
    this.status.set({ kind: "stopped" });
  }

  /** Close the current socket, or skip a pending retry, and reconnect immediately. */
  reconnect(reason: string): void {
    const live = this.#live;
    if (live) {
      live.socket.close();
      this.#lost(live.generation, reason, 0);
    } else if (this.status.get().kind === "offline") {
      void this.#connect();
    }
  }

  /**
   * Reconnect after a frame this client cannot handle. The daemon may send it again on
   * every socket, so only the first one after a stable connection is immediate.
   */
  #protocolError(live: Live, reason: string): void {
    live.socket.close();
    this.#lost(live.generation, reason, this.#attempt === 0 ? 0 : undefined);
  }

  async #connect(): Promise<void> {
    const generation = ++this.#generation;
    this.#cancelRetry();
    this.#attempt++;
    this.status.set({ kind: "connecting", attempt: this.#attempt });
    this.capabilities.set(null);
    this.#early = { generation, messages: [] };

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
    const early = this.#early?.generation === generation ? this.#early.messages : [];
    this.#early = null;
    this.#live = { generation, socket, deltas: new LiveDeltas(), held: [] };
    if (this.endpointIdentity.get() !== socket.endpointIdentity) {
      this.health.set(null);
      // Another daemon's sessions and screens must not show until its own arrive.
      this.sessionsKnown.set(false);
      this.sessions.set([]);
      this.#lastFrames.clear();
      this.terminalTitles.set(new Map());
      this.endpointIdentity.set(socket.endpointIdentity);
    }
    // Backoff resets only once the connection proves stable, so a daemon that sends
    // something this client rejects on every socket is not reconnected in a tight loop.
    this.#stable = this.clock.setTimeout(() => {
      this.#stable = null;
      if (this.#live?.generation === generation) this.#attempt = 0;
    }, STABLE_MS);
    this.status.set({ kind: "connected" });
    for (const feed of this.#feeds.values()) {
      if (this.#active.has(feed.name)) this.#send({ case: "sub", value: { name: feed.name, rowDelta: true } });
      feed.flushSize();
    }
    // The catalog needs no read: every socket's first messages carry it.
    void this.#refreshHealth(generation, socket.health);
    notify(this.#connectListeners, generation);
    // Deliver what arrived before the commit in order, as if it had arrived after.
    for (const bytes of early) this.#receive(generation, bytes);
  }

  /** Current connection generation; async work compares it before publishing. */
  get generation(): number {
    return this.#generation;
  }

  get connected(): boolean {
    return this.#live !== null;
  }

  /** Called after every successful (re)connect with that connection's generation. */
  onConnected(listener: (generation: number) => void): () => void {
    this.#connectListeners.add(listener);
    return () => this.#connectListeners.delete(listener);
  }

  /** Subscribe to one socket event kind. Listeners only see the current connection. */
  on<C extends EventCase>(kind: C, listener: (value: EventValue<C>) => void): () => void {
    let set = this.#eventListeners.get(kind);
    if (!set) {
      set = new Set();
      this.#eventListeners.set(kind, set);
    }
    set.add(listener as (value: never) => void);
    return () => set.delete(listener as (value: never) => void);
  }

  /** Typed daemon HTTP call through the shell transport. */
  call<R extends RouteName, M extends RouteMethod<R>>(
    route: R,
    method: M,
    ...options: keyof CallOptions<R, M> extends never ? [] : [options?: CallOptions<R, M>]
  ): Promise<ReplyOf<R, M>> {
    return (call as (...args: unknown[]) => Promise<ReplyOf<R, M>>)(this.transport, route, method, ...options);
  }

  /** Send a raw socket message; false when offline (the message is dropped). */
  send(payload: ClientPayload): boolean {
    const sent = this.#send(payload);
    if (sent && payload?.case === "pastePrompt" && payload.value?.name) {
      const feed = this.#feeds.get(payload.value.name);
      feed?.followLive();
      feed?.claimSize();
    }
    return sent;
  }

  #lost(generation: number, reason: string, delayOverride?: number): void {
    if (generation !== this.#generation) return;
    this.#generation++;
    this.#early = null;
    this.#cancelStable();
    if (this.#live) this.#discardHeld(this.#live);
    this.#live = null;
    this.capabilities.set(null);
    for (const feed of this.#feeds.values()) feed.connectionReset();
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

  #cancelStable(): void {
    if (this.#stable !== null) this.clock.clearTimeout(this.#stable);
    this.#stable = null;
  }

  // ---- inbound ---------------------------------------------------------------

  #receive(generation: number, bytes: Uint8Array): void {
    const live = this.#live;
    if (!live || live.generation !== generation) {
      if (this.#early?.generation === generation) this.#early.messages.push(bytes);
      return;
    }
    let event: Event;
    try {
      event = decodeEvent(bytes);
    } catch (error) {
      this.#protocolError(live, `undecodable event: ${describeError(error)}`);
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
        this.#publishSessions(payload.value.sessions);
        this.#releaseInput(live);
        break;
      case "screen":
        this.#screen(live, payload.value);
        break;
      case "clipboard": {
        const { name, runId, text } = payload.value;
        const subscription = this.#feeds.get(name);
        const current = () =>
          this.#live === live && this.#feeds.get(name) === subscription && subscription?.runId === runId;
        if (!current()) return;
        void writeClipboard(this.transport.kind, "clipboard", text, current).catch(() => {
          if (current()) this.lastError.set("Clipboard write failed");
        });
        break;
      }
      default:
        break;
    }
    if (payload.case) {
      const listeners = this.#eventListeners.get(payload.case);
      if (listeners) notify(listeners as Set<(value: unknown) => void>, payload.value);
    }
  }

  #screen(live: Live, view: ScreenView): void {
    // Expand before the feed lookup: the daemon's baseline is the last frame it sent,
    // whether or not a pane still shows it.
    let lines: readonly string[];
    try {
      lines = live.deltas.expand(view);
    } catch (error) {
      if (error instanceof DeltaError) {
        this.#protocolError(live, error.message);
        return;
      }
      throw error;
    }
    const feed = this.#feeds.get(view.name);
    if (!feed) return;
    const frame = toFrame(view, lines, feed.live.get() ?? undefined);
    feed.receive(frame);
    if (!frame.off && !frame.requestId) this.#terminalTitle(view.name, frame.title);
  }

  /** Authoritative catalog read. A push that lands meanwhile wins. */
  async refreshSessions(generation = this.#generation): Promise<void> {
    const revision = this.#catalogRevision;
    try {
      const reply = await this.call("sessions", "GET");
      if (generation !== this.#generation || revision !== this.#catalogRevision) return;
      this.#catalogRevision++;
      this.#publishSessions(reply.sessions);
    } catch (error) {
      if (generation === this.#generation) this.lastError.set(describeError(error));
    }
  }

  async #refreshHealth(generation: number, connectReply?: Uint8Array): Promise<void> {
    try {
      const health = connectReply ? fromBinary(HealthSchema, connectReply) : await this.call("health", "GET");
      if (generation === this.#generation) this.health.set(health);
    } catch (error) {
      if (generation === this.#generation) this.lastError.set(describeError(error));
    }
  }

  // ---- terminals -------------------------------------------------------------

  #terminalTitle(name: string, title: string): void {
    const previous = this.terminalTitles.get();
    if ((previous.get(name) ?? "") === title) return;
    const next = new Map(previous);
    if (title) next.set(name, title);
    else next.delete(name);
    this.terminalTitles.set(next);
  }

  #publishSessions(sessions: readonly SessionView[]): void {
    const runs = new Map(sessions.map((session) => [session.name, session.runtime?.runId]));
    // Before this socket's first session list, every open feed was subscribed on it
    // already (on connect or when opened), so that subscription follows the runs this
    // list reports. Only a later list can name a run the socket has not subscribed to.
    const subscribedToListedRuns = this.#live !== null && this.#live.held !== null;
    for (const feed of this.#feeds.values()) {
      const run = runs.get(feed.name);
      const changed = feed.runId !== undefined && feed.runId !== run;
      // The daemon retires a pane's watchers when its run ends, so a feed that outlives
      // the run (an open tab on an exited session) subscribes again to the next run.
      const started = run !== undefined && run !== feed.runId && !subscribedToListedRuns;
      feed.setRun(run);
      if (started && this.#active.has(feed.name)) {
        this.#send({ case: "sub", value: { name: feed.name, rowDelta: true } });
      }
      if (changed) {
        this.#terminalTitle(feed.name, "");
        feed.flushSize();
      }
    }
    // Kept screens and reading positions belong to listed sessions only
    // (`TerminalSessionCaches.Prune`): a new session under an ended one's name opens blank.
    for (const name of [...this.#lastFrames.keys()]) if (!runs.has(name)) this.#lastFrames.delete(name);
    for (const name of [...this.#anchors.keys()]) if (!runs.has(name)) this.#anchors.delete(name);
    this.sessions.set(sessions);
    this.sessionsKnown.set(true);
  }

  /**
   * The last screen of a terminal no pane holds, kept so reopening it shows that screen
   * until the daemon sends a new one (`TerminalSessionCaches`).
   */
  lastFrame(name: string): Frame | undefined {
    return this.#lastFrames.get(name);
  }

  /**
   * Ask the daemon to repaint every pane (`RedrawReq`); after a layout change the
   * daemon nudges alternate-screen applications to redraw at their current size.
   */
  redraw(): boolean {
    return this.#send({ case: "redraw", value: {} });
  }

  /**
   * Reference-counted terminal feed. Release it when the pane closes, and report with
   * `show` whether the pane is on screen: only shown feeds receive frames.
   */
  openTerminal(
    name: string,
    shown = true,
  ): { feed: TerminalFeed; release: () => void; show: (shown: boolean) => void } {
    let feed = this.#feeds.get(name);
    if (!feed) {
      feed = new TerminalFeed(
        name,
        (payload) => this.#send(payload),
        this.clock,
        () => this.capabilities.get()?.terminal?.scrollbackLines,
        this.#scrollBudget,
      );
      feed.setRun(this.sessions.get().find((session) => session.name === name)?.runtime?.runId);
      this.#feeds.set(name, feed);
      const saved = this.#anchors.get(name);
      this.#anchors.delete(name);
      if (saved?.generation === this.#generation) feed.restoreAnchor(saved.anchor);
    }
    feed.retain();
    const owned = feed;
    let released = false;
    let showing = false;
    const show = (next: boolean) => {
      if (released || next === showing) return;
      showing = next;
      this.#shown.set(name, (this.#shown.get(name) ?? 0) + (next ? 1 : -1));
      this.#syncActivity(name);
    };
    show(shown);
    return {
      feed: owned,
      show,
      release: () => {
        if (released) return;
        show(false);
        released = true;
        if (owned.release() > 0) return;
        this.#feeds.delete(name);
        this.#shown.delete(name);
        const last = owned.live.get();
        if (last) {
          this.#lastFrames.delete(name);
          this.#lastFrames.set(name, last);
          if (this.#lastFrames.size > LAST_FRAMES) this.#lastFrames.delete(this.#lastFrames.keys().next().value!);
        }
        const anchor = owned.anchor();
        this.#anchors.delete(name);
        if (anchor) {
          this.#anchors.set(name, { generation: this.#generation, anchor });
          if (this.#anchors.size > LAST_FRAMES) this.#anchors.delete(this.#anchors.keys().next().value!);
        }
        this.#terminalTitle(name, "");
        owned.connectionReset(false);
      },
    };
  }

  /**
   * Subscribe a feed that became shown, unsubscribe one that no pane shows. The feed
   * keeps its last screen meanwhile; the daemon answers a subscription with a complete
   * one. A hidden feed's frame title would go stale, so its pane falls back to the list's.
   */
  #syncActivity(name: string): void {
    const wanted = this.#feeds.has(name) && (this.#shown.get(name) ?? 0) > 0 && !this.page.hidden();
    if (wanted === this.#active.has(name)) return;
    if (wanted) {
      this.#active.add(name);
      this.#send({ case: "sub", value: { name, rowDelta: true } });
    } else {
      this.#active.delete(name);
      this.#terminalTitle(name, "");
      this.#send({ case: "unsub", value: { name } });
    }
  }

  /**
   * One history budget for every feed on the socket: the daemon queues a few captures
   * per connection, and warm-ups plus scrolling panes would otherwise exceed it.
   */
  readonly #scrollBudget: ScrollBudget = {
    acquire: () => {
      if (this.#scrollsInFlight >= SCROLLS_IN_FLIGHT) return false;
      this.#scrollsInFlight++;
      return true;
    },
    release: (owner, freed) => {
      this.#scrollsInFlight = Math.max(0, this.#scrollsInFlight - 1);
      if (!freed) return;
      for (const feed of [...this.#feeds.values()]) if (feed !== owner) feed.pumpHistory();
    },
  };

  #send(payload: ClientPayload): boolean {
    const live = this.#live;
    if (!live) return false;
    if (live.held && (payload?.case === "keys" || payload?.case === "paste")) {
      live.held.push(payload);
      return true;
    }
    live.socket.send(encodeClient(payload));
    return true;
  }

  #runOf(name: string | undefined): bigint | undefined {
    return this.#feeds.get(name ?? "")?.runId;
  }

  /**
   * Drop input still held for a socket that closed before its first session list. The
   * feeds reported it as sent, so their panes count it as lost keystrokes instead.
   */
  #discardHeld(live: Live): void {
    const held = live.held;
    live.held = null;
    for (const payload of held ?? []) {
      if (payload?.case !== "keys") continue;
      const { name, keys, literal } = payload.value;
      this.#feeds.get(name ?? "")?.inputLost(keys ?? [], !!literal);
    }
  }

  /**
   * Send the input held for this socket's first session list, naming the runs it
   * reported. Typed input follows the session to its current run; an image upload is
   * bound to the run it was pasted into and is dropped unless that run is current.
   */
  #releaseInput(live: Live): void {
    const held = live.held;
    live.held = null;
    for (const payload of held ?? []) {
      if (payload?.case === "keys") payload.value.runId = this.#runOf(payload.value.name);
      else if (payload?.case === "paste") {
        const run = this.#runOf(payload.value.name);
        if (payload.value.imageData?.length && payload.value.runId !== run) continue;
        payload.value.runId = run;
      }
      live.socket.send(encodeClient(payload));
    }
  }
}
