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
//! - Listed titles have their own owner, `listedTitles`: each catalog seeds it and a
//!   title delta (an agent's spinner) updates it alone, so `sessions` changes only when
//!   the catalog does.
//! - A catalog push supersedes any HTTP read that started before it. A title delta does
//!   not: the read applies it over its own titles when it names the same run.
//! - Messages reaching a connecting attempt before its commit are replayed after it.
//! - Row-delta baselines are per socket and track every live frame, shown or not.
//! - A feed is subscribed only while a pane shows it on a shown page.
//! - A connected socket that receives nothing for `SILENCE_MS` is replaced (`liveness.ts`).
//! - A browser the daemon no longer admits waits `unpaired`, without retrying, until
//!   `reconnect` after pairing again (`transport/pairing.ts`).

import { fromBinary } from "@bufbuild/protobuf";
import { writeClipboard } from "../platform/clipboard";
import { documentVisibility, type PageVisibility } from "../platform/pageVisibility";
import {
  type Capabilities,
  type Event,
  type Health,
  HealthSchema,
  type ScreenView,
  type SessionTitle,
  type SessionView,
} from "../protocol/gen/slopworld_pb";
import { type CallOptions, call, type ReplyOf, type RouteMethod, type RouteName } from "../protocol/rpc";
import { type ClientPayload, decodeEvent, describeError, encodeClient } from "../protocol/wire";
import { DeltaError, type Frame, LiveDeltas, toFrame } from "../terminal/frames";
import { type PairingEnd, PairingRequired } from "../transport/pairing";
import type { DaemonSocket, Transport } from "../transport/types";
import { browserClock, type HubClock } from "./clock";
import { browserLiveness, type Liveness } from "./liveness";
import { type HistoryAnchor, type ScrollBudget, TerminalFeed } from "./terminal";
import { notify, Value } from "./value";

export type ConnectionStatus =
  | { kind: "connecting"; attempt: number }
  | { kind: "connected" }
  | { kind: "offline"; reason: string; retryInMs: number }
  | { kind: "unpaired"; end: PairingEnd }
  | { kind: "stopped" };

export type EventCase = Exclude<Event["payload"]["case"], undefined>;
export type EventValue<C extends EventCase> = Extract<Event["payload"], { case: C }>["value"];

const RETRY_MIN_MS = 500;
const RETRY_MAX_MS = 5000;
const STABLE_MS = 10_000;
/**
 * Silence after which a connected socket is presumed dead. The daemon sends a heartbeat
 * after 20 s without other traffic, so a live socket is never this quiet.
 */
const SILENCE_MS = 45_000;
/** How often the watchdog looks. Silence must last two looks, so messages a frozen page
 * delivers late on waking still count. */
const LIVENESS_TICK_MS = 5_000;
/**
 * After the network comes back, a socket that stays silent this long belongs to the old
 * path: a live one carries at least a heartbeat (20 s) by then. Shorter would replace
 * nearly every idle socket that survived the change.
 */
const ONLINE_GRACE_MS = 25_000;
/** History captures the daemon queues per connection; it drops any beyond them. */
const SCROLLS_IN_FLIGHT = 4;
/**
 * How long after this client's input to a terminal its program may write the clipboard
 * unasked. A yank or a copy-mode selection answers a keystroke at once; a later write
 * waits in `clipboardRequest` for the user, and so does a quick write the browser refused
 * for want of a user gesture (WebKit refuses any outside a click or keypress).
 */
const CLIPBOARD_GRACE_MS = 5000;

/** An OSC 52 write that no recent input explains, or that the browser refused unasked. */
export interface ClipboardRequest {
  readonly name: string;
  readonly text: string;
  /**
   * Write it now; call from a user gesture. A request for an ended run does nothing.
   * Rejects when the write fails, so the caller can say so.
   */
  accept(): Promise<void>;
}

/** Closed terminals whose last screen is kept for reopening. */
const LAST_FRAMES = 32;

/** Input for the session it was typed into, which may have another name once it is sent. */
interface HeldInput {
  readonly payload: ClientPayload;
  /** The session's ID; absent when it was in no list yet. */
  readonly session?: string;
}

interface Live {
  readonly generation: number;
  readonly socket: DaemonSocket;
  readonly deltas: LiveDeltas;
  /**
   * Terminal input sent before this socket's first session list. A restarted daemon
   * numbers runs afresh and drops input naming the old run, so it waits for the new one.
   */
  held: HeldInput[] | null;
  /** Daemon messages handled on this socket, which an `ack` reports (`frameAcks`). */
  handled: number;
  /** When the last message arrived (`Liveness.now`). */
  received: number;
  /** Silence passed `SILENCE_MS` at the previous look. */
  silent: boolean;
  /** When the network came back while this socket was open, until it next receives. */
  online: number | null;
  readonly unwatch: () => void;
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
  /** Each listed session's title, by name: the catalog's, then its title deltas. */
  readonly listedTitles = new Value<ReadonlyMap<string, string>>(new Map());
  /** The latest terminal clipboard write waiting for the user; a newer one replaces it. */
  readonly clipboardRequest = new Value<ClipboardRequest | null>(null);

  #generation = 0;
  #live: Live | null = null;
  #attempt = 0;
  #retry: unknown = null;
  #stable: unknown = null;
  #early: { generation: number; messages: Uint8Array[] } | null = null;
  #catalogRevision = 0;
  /** Title deltas since the last pushed list, latest per name; `#titleDeltaSeq` orders them. */
  readonly #titleDeltas = new Map<string, { runId: bigint; title: string; seq: number }>();
  #titleDeltaSeq = 0;
  #scrollsInFlight = 0;
  readonly #feeds = new Map<string, TerminalFeed>();
  /** Terminals this client sent input to within `CLIPBOARD_GRACE_MS`, with the expiry timer. */
  readonly #recentInput = new Map<string, unknown>();
  readonly #shown = new Map<string, number>();
  readonly #active = new Set<string>();
  readonly #lastFrames = new Map<string, Frame>();
  /** Reading positions of closed terminals, with the connection they belong to. */
  readonly #anchors = new Map<string, { generation: number; anchor: HistoryAnchor }>();
  readonly #eventListeners = new Map<EventCase, Set<(value: never) => void>>();
  readonly #connectListeners = new Set<(generation: number) => void>();

  constructor(
    readonly transport: Transport,
    readonly clock: HubClock = browserClock,
    readonly page: PageVisibility = documentVisibility,
    readonly liveness: Liveness = browserLiveness,
  ) {
    page.subscribe(() => {
      for (const name of [...this.#feeds.keys()]) this.#syncActivity(name);
    });
    liveness.onOnline(() => {
      if (this.#live && this.#live.online === null) this.#live.online = liveness.now();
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
    this.#live?.unwatch();
    this.#live?.socket.close();
    this.#live = null;
    for (const feed of this.#feeds.values()) feed.connectionReset();
    this.status.set({ kind: "stopped" });
  }

  reconnect(reason: string): void {
    const live = this.#live;
    if (live) {
      live.socket.close();
      this.#lost(live.generation, reason, 0);
    } else if (this.status.get().kind === "offline" || this.status.get().kind === "unpaired") {
      void this.#connect();
    }
  }

  /** Reconnect after an unhandled frame; only the first after a stable connection is immediate. */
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
      if (error instanceof PairingRequired) this.#unpaired(generation, error.end);
      else this.#lost(generation, describeError(error));
      return;
    }
    if (generation !== this.#generation) {
      socket.close();
      return;
    }

    // Commit the connection, then restore everything that belongs to a socket.
    const early = this.#early?.generation === generation ? this.#early.messages : [];
    this.#early = null;
    this.#live = {
      generation,
      socket,
      deltas: new LiveDeltas(),
      held: [],
      handled: 0,
      received: this.liveness.now(),
      silent: false,
      online: null,
      unwatch: this.liveness.every(LIVENESS_TICK_MS, () => this.#checkLiveness(generation)),
    };
    if (this.endpointIdentity.get() !== socket.endpointIdentity) {
      this.health.set(null);
      this.sessionsKnown.set(false);
      this.sessions.set([]);
      this.#lastFrames.clear();
      this.terminalTitles.set(new Map());
      this.listedTitles.set(new Map());
      this.endpointIdentity.set(socket.endpointIdentity);
    }
    // Backoff resets only once the connection stays up, so repeated protocol errors back off.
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
    if (!this.#drop(generation)) return;
    const retryInMs = delayOverride ?? Math.min(RETRY_MAX_MS, RETRY_MIN_MS * 2 ** Math.max(0, this.#attempt - 1));
    this.status.set({ kind: "offline", reason, retryInMs });
    this.#retry = this.clock.setTimeout(() => {
      this.#retry = null;
      void this.#connect();
    }, retryInMs);
  }

  /** Retrying cannot help: the same credentials get the same 401 until the user pairs. */
  #unpaired(generation: number, end: PairingEnd): void {
    if (!this.#drop(generation)) return;
    this.status.set({ kind: "unpaired", end });
  }

  /** End the current attempt or connection; false when `generation` is already stale. */
  #drop(generation: number): boolean {
    if (generation !== this.#generation) return false;
    this.#generation++;
    this.#early = null;
    this.#cancelStable();
    if (this.#live) this.#discardHeld(this.#live);
    this.#live?.unwatch();
    this.#live = null;
    this.capabilities.set(null);
    for (const feed of this.#feeds.values()) feed.connectionReset();
    return true;
  }

  /** Replace a socket that stopped receiving: a half-open path never reports itself. */
  #checkLiveness(generation: number): void {
    const live = this.#live;
    if (!live || live.generation !== generation) return;
    const now = this.liveness.now();
    if (live.online !== null && now - live.online >= ONLINE_GRACE_MS) {
      this.reconnect("the network changed");
      return;
    }
    const silent = now - live.received > SILENCE_MS;
    if (silent && live.silent) {
      this.reconnect(`no message from the daemon for ${Math.round((now - live.received) / 1000)} s`);
      return;
    }
    live.silent = silent;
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
    live.handled++;
    live.received = this.liveness.now();
    live.silent = false;
    live.online = null;
    this.#handle(live, bytes);
    // Acknowledge once handled, so a busy page slows its frames as a slow link does.
    // The first message carries the capabilities that allow it.
    if (this.#live === live && this.capabilities.get()?.frameAcks)
      live.socket.send(encodeClient({ case: "ack", value: { messages: BigInt(live.handled) } }));
  }

  #handle(live: Live, bytes: Uint8Array): void {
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
        // A push is newer than any HTTP read already in flight, and than every title
        // delta before it: the daemon emits lists and deltas in the order it read them.
        this.#catalogRevision++;
        this.#titleDeltas.clear();
        this.#publishSessions(payload.value.sessions);
        this.#releaseInput(live);
        break;
      case "sessionTitles":
        this.#listedTitlesMoved(payload.value.titles);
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
        const request: ClipboardRequest = {
          name,
          text,
          accept: () => writeClipboard(this.transport.kind, "clipboard", text, current),
        };
        if (!this.#recentInput.has(name)) this.clipboardRequest.set(request);
        // Without a gesture behind it the browser may refuse; the prompt's click then retries.
        else void request.accept().catch(() => current() && this.clipboardRequest.set(request));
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
    // Expand even for unshown feeds: the daemon's baseline is the last frame it sent.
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

  /**
   * Authoritative catalog read. A push that lands meanwhile wins; a title delta that lands
   * meanwhile may be newer than the title the read saw, so it is kept.
   */
  async refreshSessions(generation = this.#generation): Promise<void> {
    const revision = this.#catalogRevision;
    const deltas = this.#titleDeltaSeq;
    try {
      const reply = await this.call("sessions", "GET");
      if (generation !== this.#generation || revision !== this.#catalogRevision) return;
      this.#catalogRevision++;
      this.#publishSessions(reply.sessions, deltas);
    } catch {
      // The socket pushes the catalog on every change, and the next push repairs a missed read.
    }
  }

  async #refreshHealth(generation: number, connectReply?: Uint8Array): Promise<void> {
    try {
      const health = connectReply ? fromBinary(HealthSchema, connectReply) : await this.call("health", "GET");
      if (generation === this.#generation) this.health.set(health);
    } catch {
      // Health keeps its last value; the next connection reads it again.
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

  /** `deltasAfter`: title deltas past this sequence number outrank the list's titles. */
  #publishSessions(sessions: readonly SessionView[], deltasAfter = Infinity): void {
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
    // Kept screens and positions belong to listed sessions: a reused name opens blank.
    for (const name of [...this.#lastFrames.keys()]) if (!runs.has(name)) this.#lastFrames.delete(name);
    for (const name of [...this.#anchors.keys()]) if (!runs.has(name)) this.#anchors.delete(name);
    // The daemon retires the delta baselines of deleted or renamed sessions, so no delta
    // can follow for them. A subscribed name keeps its baseline: an HTTP catalog read can
    // predate a session whose frames this socket already carries.
    this.#live?.deltas.retain((name) => runs.has(name) || this.#active.has(name));
    const titles = new Map(sessions.map((session) => [session.name, session.runtime?.title ?? ""]));
    for (const session of sessions) {
      const delta = this.#titleDeltas.get(session.name);
      if (delta && delta.seq > deltasAfter && delta.runId === (session.runtime?.runId ?? 0n))
        titles.set(session.name, delta.title);
    }
    this.#setListedTitles(titles);
    this.sessions.set(sessions);
    this.sessionsKnown.set(true);
  }

  /** A title delta names rows of the current catalog; a row on another run ignores it. */
  #listedTitlesMoved(titles: readonly SessionTitle[]): void {
    const runs = new Map(this.sessions.get().map((session) => [session.name, session.runtime?.runId ?? 0n]));
    const next = new Map(this.listedTitles.get());
    const seq = ++this.#titleDeltaSeq;
    for (const { name, runId, title } of titles) {
      // Kept for a catalog read already in flight, which may hold an older title.
      this.#titleDeltas.set(name, { runId, title, seq });
      if (runs.get(name) === runId) next.set(name, title);
    }
    this.#setListedTitles(next);
  }

  #setListedTitles(next: ReadonlyMap<string, string>): void {
    const previous = this.listedTitles.get();
    const same = previous.size === next.size && [...next].every(([name, title]) => previous.get(name) === title);
    if (!same) this.listedTitles.set(next);
  }

  /**
   * The last screen of a terminal no pane holds, kept so reopening it shows that screen
   * until the daemon sends a new one.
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

  /** Reference-counted terminal feed; only feeds reported shown via `show` get frames. */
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
        () => this.#active.has(name),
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

  /** A hidden feed's frame title would go stale, so its pane falls back to the list's. */
  #syncActivity(name: string): void {
    const feed = this.#feeds.get(name);
    if (!feed) return;
    const wanted = (this.#shown.get(name) ?? 0) > 0 && !this.page.hidden();
    if (wanted === this.#active.has(name)) return;
    if (wanted) {
      this.#active.add(name);
      this.#send({ case: "sub", value: { name, rowDelta: true } });
      feed.pumpHistory();
    } else {
      this.#active.delete(name);
      this.#terminalTitle(name, "");
      this.#send({ case: "unsub", value: { name } });
    }
  }

  /** One capture budget per socket: the daemon queues only a few per connection. */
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
      const typedInto = this.sessions.get().find(({ name }) => name === payload.value.name);
      // Noted once it is sent, for the session it then goes to.
      live.held.push({ payload, session: typedInto?.id });
      return true;
    }
    live.socket.send(encodeClient(payload));
    this.#noteInput(payload);
    return true;
  }

  /** Input to a terminal opens its clipboard grace period (`CLIPBOARD_GRACE_MS`). */
  #noteInput(payload: ClientPayload): void {
    const typed =
      payload?.case === "keys" ||
      payload?.case === "paste" ||
      payload?.case === "mouse" ||
      payload?.case === "pastePrompt";
    const name = typed ? payload.value?.name : undefined;
    if (!name) return;
    this.clock.clearTimeout(this.#recentInput.get(name));
    this.#recentInput.set(
      name,
      this.clock.setTimeout(() => this.#recentInput.delete(name), CLIPBOARD_GRACE_MS),
    );
  }

  /** Drop input still held for a socket that closed before its first session list. */
  #discardHeld(live: Live): void {
    const held = live.held;
    live.held = null;
    for (const { payload } of held ?? []) this.#inputLost(payload);
  }

  /** The feed reported held input as sent, so its pane counts it as lost keystrokes instead. */
  #inputLost(payload: ClientPayload): void {
    if (payload?.case !== "keys") return;
    const { name, keys, literal } = payload.value;
    this.#feeds.get(name ?? "")?.inputLost(keys ?? [], !!literal);
  }

  /**
   * Input goes to the session it was typed into, under the name the new list gives it: another
   * session may have taken the old name meanwhile. Typed input follows the session's current
   * run; an image upload only the run it was pasted into.
   */
  #releaseInput(live: Live): void {
    const held = live.held;
    live.held = null;
    for (const { payload, session } of held ?? []) {
      if (payload?.case !== "keys" && payload?.case !== "paste") continue;
      const target = this.sessions
        .get()
        .find(({ id, name }) => (session ? id === session : name === payload.value.name));
      if (session && !target) {
        this.#inputLost(payload);
        continue;
      }
      const run = target?.runtime?.runId;
      if (payload.case === "paste" && payload.value.imageData?.length && payload.value.runId !== run) continue;
      if (target) payload.value.name = target.name;
      payload.value.runId = run;
      live.socket.send(encodeClient(payload));
      this.#noteInput(payload);
    }
  }
}
