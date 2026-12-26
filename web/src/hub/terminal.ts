//! One terminal subscription: live frames, a pinned history view, and ordered
//! terminal input. The hub owns socket and session identity.
//!
//! History scrolls locally over received rows (`HistoryRows`), with up to three captures
//! per terminal in flight within the hub's socket budget. `collectAll` fetches every
//! history row within the client cap, for Select all.

import type { ClientPayload } from "../protocol/wire";
import type { Frame } from "../terminal/frames";
import { HistoryRows, liveShift } from "../terminal/historyRows";
import { terminalLatency } from "../terminal/latency";
import { scalarCount } from "../terminal/sgr";
import type { HubClock } from "./clock";
import { Value } from "./value";

export interface TerminalSize {
  readonly cols: number;
  readonly rows: number;
}

/** Keystrokes in one `keys` message: characters for literal text, else key names. */
export function keystrokeCount(keys: readonly string[], literal: boolean): number {
  return literal ? keys.reduce((sum, key) => sum + scalarCount(key), 0) : keys.length;
}

export type MouseAction = "press" | "release" | "drag" | "wheelup" | "wheeldown";

/**
 * After this long a capture counts as late: its rows may be asked for again. It keeps its
 * budget slot and its reply is still used, since on a slow link every reply is late and
 * the daemon's queue still holds it.
 */
const HISTORY_LATE_MS = 1500;
/** After this long its slot is freed, since the daemon skips some captures without a reply. */
const HISTORY_FREE_MS = 10_000;
/** After this long its reply is no longer awaited either. */
const HISTORY_FORGET_MS = 60_000;
/**
 * History captures in flight per terminal. One reply brings half a screen of new rows,
 * so a single request per round trip falls behind a fast wheel. The daemon queues
 * four per connection and drops the rest; leave one for other panes.
 */
const HISTORY_IN_FLIGHT = 3;

export interface ScrollBudget {
  acquire(): boolean;
  /** A capture ended. `freed` is false for one whose request never left. */
  release(owner: TerminalFeed, freed: boolean): void;
}

const UNLIMITED: ScrollBudget = { acquire: () => true, release: () => undefined };
let nextRequestId = 0n;

const MAX_HISTORY = 10_000;
/** A collection that has not completed by then gives up: the daemon stopped answering. */
const COLLECT_TIMEOUT_MS = 30_000;

/** The whole buffer: history rows within the client cap, oldest first, then the live screen. */
export interface BufferRows {
  /** Bottom-relative row of `lines[0]`: 0 is the live top, history rows are negative. */
  readonly first: number;
  readonly cols: number;
  readonly lines: readonly string[];
}

interface PendingCapture {
  readonly off: number;
  readonly epoch: number;
  late: boolean;
  /** Still counted against the budget. */
  holdsSlot: boolean;
  timer: unknown;
}

interface Collector {
  readonly epoch: number;
  readonly done: (rows: BufferRows | null) => void;
  readonly timer: unknown;
}

/**
 * Where a closed terminal was reading history: reopening the
 * same run on the same connection returns there, moved by the rows that scrolled in.
 */
export interface HistoryAnchor {
  readonly runId: bigint | undefined;
  readonly cols: number;
  readonly rows: number;
  readonly altScreen: boolean;
  readonly seq: bigint;
  readonly history: number;
  readonly scrolled: number;
  readonly position: number;
  readonly view: Frame | null;
}

/** Rows to add to the saved position, or undefined when the anchor no longer applies. */
export function anchorShift(anchor: HistoryAnchor, runId: bigint | undefined, live: Frame): number | undefined {
  if (
    runId !== anchor.runId ||
    live.cols !== anchor.cols ||
    live.rows !== anchor.rows ||
    live.altScreen !== anchor.altScreen
  ) {
    return undefined;
  }
  if (live.seq === anchor.seq) return live.history === anchor.history ? 0 : undefined;
  const shift = live.scrolled - anchor.scrolled;
  // Fewer rows, or the saved one scrolled out: history was discarded or overrun.
  return live.history >= anchor.history && shift >= 0 && anchor.position + shift <= live.history ? shift : undefined;
}

export class TerminalFeed {
  readonly live = new Value<Frame | null>(null);
  /** The history view, or null on the live screen. */
  readonly history = new Value<Frame | null>(null);
  readonly reset = new Value(0);
  /**
   * Keystrokes `keys()` accepted that never reached the daemon: input held for a new
   * socket's first session list is lost with that socket. Only ever grows.
   */
  readonly lostKeystrokes = new Value(0);

  #refs = 0;
  #size: TerminalSize | null = null;
  #sentSize: TerminalSize | null = null;
  /** Lines above the live bottom, fractional; 0 is the live screen. */
  #pos = 0;
  /** +1 when the last move went back into history, -1 towards live. */
  #direction = 1;
  readonly #rows = new HistoryRows(() => this.#maxHistory());
  /** Changes whenever indexed rows are dropped, so a reply for older rows is ignored. */
  #epoch = 0;
  #warmed = false;
  #lastShift = 0;
  readonly #pending = new Map<bigint, PendingCapture>();
  #runId: bigint | undefined;
  #freshScreen = false;
  #misfit = false;
  /** A saved reading position, applied to the first live frame. */
  #restore: HistoryAnchor | undefined;
  readonly #collectors = new Set<Collector>();

  constructor(
    readonly name: string,
    private readonly send: (payload: ClientPayload) => boolean,
    private readonly clock: HubClock,
    private readonly scrollbackLimit: () => number | undefined,
    private readonly scrolls: ScrollBudget = UNLIMITED,
    private readonly canCapture: () => boolean = () => true,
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

  /** The reading position to keep when the last pane closes, if any. */
  anchor(): HistoryAnchor | undefined {
    const live = this.live.get();
    if (!this.#pos || !live) return undefined;
    return {
      runId: this.#runId,
      cols: live.cols,
      rows: live.rows,
      altScreen: live.altScreen,
      seq: live.seq,
      history: live.history,
      scrolled: live.scrolled,
      position: this.#pos,
      view: this.history.get(),
    };
  }

  /** Return to `anchor` with the first live frame; the size waits so it cannot reflow first. */
  restoreAnchor(anchor: HistoryAnchor): void {
    this.#restore = anchor;
  }

  /** Count held `keys` input the hub discarded with its socket. */
  inputLost(keys: readonly string[], literal: boolean): void {
    this.lostKeystrokes.set(this.lostKeystrokes.get() + keystrokeCount(keys, literal));
  }

  connectionReset(keepLive = true): void {
    this.#restore = undefined;
    this.#cancelScroll();
    this.#forgetRows();
    this.#freshScreen = false;
    this.#misfit = false;
    terminalLatency.reset(this.name);
    this.#sentSize = null;
    this.#pos = 0;
    this.reset.set(this.reset.get() + 1);
    this.history.set(null);
    if (!keepLive) this.live.set(null);
    this.#finishCollectors();
  }

  receive(frame: Frame): void {
    if (frame.off === 0 && frame.requestId === 0n) {
      this.#receiveLive(frame);
      return;
    }
    const pending = this.#pending.get(frame.requestId);
    if (!pending) return;
    // Replies come in request order, so older requests without one were dropped by the daemon.
    for (const requestId of [...this.#pending.keys()]) if (requestId <= frame.requestId) this.#settle(requestId);
    const live = this.live.get();
    if (pending.epoch !== this.#epoch || !live) {
      this.#pump();
      this.#finishCollectors();
      return;
    }
    if (live.altScreen || frame.cols !== live.cols || frame.rows !== live.rows) {
      // Ask again once; repeated misses mean the size moved without a live frame yet.
      if (!this.#misfit) {
        this.#misfit = true;
        this.#pump();
      }
      return;
    }
    this.#misfit = false;
    if (!frame.off) {
      // The daemon has no history here (cleared or too short): back to live.
      this.followLive();
      return;
    }
    // The capture's own count places it, even when output parsed after its live sequence.
    const shift = live.scrolled - frame.scrolled;
    this.#rows.add(frame, shift === 0 && frame.seq === live.seq, shift);
    // Captures fill a missing view; a shown one stays pinned.
    if (!this.#shownAtPosition()) this.#compose();
    this.#pump();
    this.#finishCollectors();
  }

  #maxHistory(): number {
    return Math.max(1, Math.min(MAX_HISTORY, this.scrollbackLimit() ?? MAX_HISTORY));
  }

  #receiveLive(frame: Frame): void {
    this.#misfit = false;
    const previous = this.live.get();
    const shift = liveShift(previous, frame);
    const kept = this.#rows.updateLive(frame, previous, shift);
    if (!kept) {
      this.#epoch++;
      this.#warmed = false;
      if (previous) this.followLive();
    }
    this.#lastShift = kept ? shift : 0;
    terminalLatency.receive(frame);
    this.#freshScreen = true;
    this.live.set(frame);
    const restore = this.#restore;
    if (restore) {
      this.#restore = undefined;
      const moved = anchorShift(restore, this.#runId, frame);
      const max = Math.min(frame.history, this.#maxHistory());
      if (moved !== undefined && max > 0) {
        this.#pos = Math.min(max, restore.position + moved);
        // Show the saved view at its new offset while the rows are captured again.
        if (restore.view) this.history.set({ ...restore.view, off: restore.view.off + moved });
      } else {
        this.flushSize();
      }
    }
    // The reader stays on the same lines while new output scrolls in below.
    if (kept && this.#pos && shift > 0) this.#pos = Math.min(frame.history, this.#maxHistory(), this.#pos + shift);
    // Pin the displayed view while output streams:
    // its rows, the live tail included, stay as they were and only move with the scroll.
    // Rebuilding it would redraw the live rows under unchanged history rows, so a TUI
    // redrawing its live region would tear the view in two.
    const shown = this.history.get();
    if (this.#pos && kept && shown && shift > 0 && shown.off + shift === this.#offset()) {
      this.history.set({ ...shown, off: shown.off + shift });
    } else if (this.#pos && !this.#shownAtPosition()) {
      this.#compose();
    }
    this.#pump();
    // Last, after listeners moved their bottom-relative rows with this frame.
    this.#finishCollectors();
  }

  /** The whole-row history offset of the reading position. */
  #offset(): number {
    return Math.ceil(this.#pos - 1e-6);
  }

  /** Whether the shown view already represents the reading position. */
  #shownAtPosition(): boolean {
    const shown = this.history.get();
    return (
      !!shown && shown.off === this.#offset() && Math.abs((shown.shift ?? 0) - (this.#offset() - this.#pos)) < 1e-6
    );
  }

  resize(size: TerminalSize): void {
    this.#size = size;
    this.flushSize();
  }

  /**
   * After input this client owns the session's size: the daemon ignores resizes from
   * clients that have not typed since another one did, so send ours again if the
   * session's size differs from it.
   */
  claimSize(): void {
    const size = this.#size;
    const live = this.live.get();
    if (!size || !live || (live.cols === size.cols && live.rows === size.rows)) return;
    this.#sentSize = null;
    this.flushSize();
  }

  /** History offsets count physical rows at the daemon's width: no reflow while reading. */
  flushSize(): void {
    const size = this.#size;
    if (
      !size ||
      this.#pos ||
      this.#restore ||
      (size.cols === this.#sentSize?.cols && size.rows === this.#sentSize.rows)
    )
      return;
    if (this.send({ case: "resize", value: { name: this.name, ...size } })) this.#sentSize = size;
  }

  keys(keys: string[], literal: boolean): boolean {
    if (!keys.length) return true;
    this.followLive();
    const traceId = terminalLatency.start(this.name);
    if (!this.send({ case: "keys", value: { name: this.name, keys, literal, traceId, runId: this.#runId } })) {
      terminalLatency.cancel(traceId);
      return false;
    }
    this.claimSize();
    return true;
  }

  paste(text: string): void {
    if (!text) return;
    this.followLive();
    const traceId = terminalLatency.start(this.name);
    if (!this.send({ case: "paste", value: { name: this.name, text, traceId, runId: this.#runId } })) {
      terminalLatency.cancel(traceId);
      return;
    }
    this.claimSize();
  }

  pasteImage(imageData: Uint8Array): void {
    // Run 0 is a real run: the daemon numbers a session's runs from 0, and adopted
    // sessions keep it. Only an unknown run withholds the upload.
    if (!imageData.length || this.#runId === undefined) return;
    this.followLive();
    if (this.send({ case: "paste", value: { name: this.name, imageData, runId: this.#runId } })) this.claimSize();
  }

  mouse(action: MouseAction, col: number, row: number, button = 0, count = 1): boolean {
    return (
      this.#freshScreen && this.send({ case: "mouse", value: { name: this.name, action, button, col, row, count } })
    );
  }

  /** Lines that can be scrolled back: the daemon's history within the client cap. */
  get historyMax(): number {
    const live = this.live.get();
    return !this.#freshScreen || !live || live.altScreen ? 0 : Math.min(live.history, this.#maxHistory());
  }

  /** Rows the last live frame scrolled by; a selection moves with them. */
  get lastShift(): number {
    return this.#lastShift;
  }

  /** Positive values scroll back; fractions move part of a line. */
  scrollBy(delta: number): void {
    this.scrollTo(this.#pos + delta);
  }

  /** Put the view `position` lines above the live bottom. */
  scrollTo(position: number): void {
    const max = this.historyMax;
    if (!max && position > 0) return;
    const pos = Math.max(0, Math.min(max, position));
    if (pos === this.#pos) return;
    if (pos <= 0.001) {
      this.followLive();
      return;
    }
    this.#direction = pos > this.#pos ? 1 : -1;
    this.#pos = pos;
    this.#compose();
    this.#pump();
  }

  /** The view assembled from known rows; while rows are missing the last view stays. */
  #compose(): void {
    const live = this.live.get();
    if (!live || !this.#pos) return;
    const off = this.#offset();
    const shift = off - this.#pos;
    const rows = shift > 0 ? live.rows + 1 : live.rows;
    const lines: string[] = [];
    for (let i = 0; i < rows; i++) {
      const global = i - off;
      const line = global >= 0 ? (live.lines[global] ?? "") : this.#rows.line(global);
      if (line === undefined) return;
      lines.push(line);
    }
    this.history.set({
      ...live,
      off,
      requestId: 0n,
      lines: lines.slice(0, live.rows),
      shift: shift > 0 ? shift : undefined,
      below: shift > 0 ? lines[live.rows] : undefined,
    });
  }

  pumpHistory(): void {
    this.#pump();
  }

  /** What the view lacks first, then lookahead; a live pane warms one window once. */
  #pump(): void {
    if (!this.canCapture()) return;
    const live = this.live.get();
    if (!live || live.altScreen || !this.#freshScreen) return;
    const max = Math.min(live.history, this.#maxHistory());
    if (!max) return;
    // The view's own gaps come first while reading history; a collection takes what remains.
    if (this.#collectors.size && !this.#pos) this.#pumpCollect(live.rows, max);
    if (!this.#pos) {
      if (this.#pending.size || this.#warmed || live.appMouse || live.rows < 2) return;
      const offset = this.#rows.prefetchOffset(0, live.rows, true, max);
      if (offset === undefined || this.#request(offset)) this.#warmed = true;
      return;
    }
    while (this.#mayRequest()) {
      const offset = this.#nextCapture(live.rows, max);
      if (offset === undefined) break;
      if (!this.#request(offset)) return;
    }
    if (this.#collectors.size) this.#pumpCollect(live.rows, max);
  }

  /** Ask for the oldest missing history rows until the in-flight budget is spent. */
  #pumpCollect(rows: number, max: number): void {
    while (this.#mayRequest()) {
      const gap = this.#rows.firstMissing(-max, 0, this.#coming(rows));
      // A capture at `off` holds global rows [-off, -off + rows).
      if (gap === undefined || !this.#request(Math.max(1, Math.min(max, -gap)))) return;
    }
  }

  /** Whether the in-flight limit has room; with every capture late, one more probes for lost ones. */
  #mayRequest(): boolean {
    const holding = [...this.#pending.values()].filter(({ holdsSlot }) => holdsSlot);
    return holding.length < HISTORY_IN_FLIGHT || holding.every(({ late }) => late);
  }

  /** Rows already asked for in this epoch and not late. */
  #coming(rows: number): (global: number) => boolean {
    const asked = [...this.#pending.values()].filter((pending) => pending.epoch === this.#epoch && !pending.late);
    return (global) => asked.some((pending) => global >= -pending.off && global < -pending.off + rows);
  }

  /**
   * Fetch every history row within the client cap, then call `done` with the whole
   * buffer; null when the rows were dropped first (new run, size or screen mode, cleared
   * history, reconnect) or the daemon stopped answering. Rows that scroll in meanwhile are
   * fetched too. The alternate screen has no history: its buffer is the screen. Returns
   * a cancel that drops the request without calling `done`.
   */
  collectAll(done: (rows: BufferRows | null) => void): () => void {
    const collector: Collector = {
      epoch: this.#epoch,
      done,
      timer: this.clock.setTimeout(() => this.#endCollector(collector, null), COLLECT_TIMEOUT_MS),
    };
    this.#collectors.add(collector);
    this.#pump();
    this.#finishCollectors();
    return () => this.#endCollector(collector, undefined);
  }

  /** Complete or fail every collector the current rows decide. */
  #finishCollectors(): void {
    if (!this.#collectors.size) return;
    const live = this.live.get();
    const rows = live ? this.#buffer(live) : null;
    for (const collector of [...this.#collectors]) {
      if (!live || collector.epoch !== this.#epoch) this.#endCollector(collector, null);
      else if (rows) this.#endCollector(collector, rows);
    }
  }

  /** The whole buffer when every row is known, else undefined. */
  #buffer(live: Frame): BufferRows | undefined {
    const max = live.altScreen ? 0 : Math.min(live.history, this.#maxHistory());
    if (this.#rows.firstMissing(-max, 0) !== undefined) return undefined;
    const lines: string[] = [];
    for (let global = -max; global < 0; global++) lines.push(this.#rows.line(global)!);
    lines.push(...live.lines);
    return { first: max ? -max : 0, cols: live.cols, lines };
  }

  /** `rows` undefined cancels quietly. */
  #endCollector(collector: Collector, rows: BufferRows | null | undefined): void {
    if (!this.#collectors.delete(collector)) return;
    this.clock.clearTimeout(collector.timer);
    if (rows !== undefined) collector.done(rows);
  }

  #nextCapture(rows: number, max: number): number | undefined {
    const coming = this.#coming(rows);
    const off = Math.ceil(this.#pos - 1e-6);
    // A capture at `off` holds global rows [-off, -off + rows): ask from the first hole.
    const gap = this.#rows.firstMissing(-off, -off + rows + (off > this.#pos ? 1 : 0), coming);
    if (gap !== undefined) return Math.max(1, Math.min(max, -gap));
    return this.#rows.prefetchOffset(off, rows, this.#direction > 0, max, coming);
  }

  #request(off: number): boolean {
    if (!this.scrolls.acquire()) return false;
    const requestId = ++nextRequestId;
    if (!this.send({ case: "scroll", value: { name: this.name, off, requestId } })) {
      this.scrolls.release(this, false);
      return false;
    }
    const pending: PendingCapture = { off, epoch: this.#epoch, late: false, holdsSlot: true, timer: undefined };
    pending.timer = this.clock.setTimeout(() => {
      pending.late = true;
      pending.timer = this.clock.setTimeout(() => {
        pending.timer = this.clock.setTimeout(() => this.#settle(requestId), HISTORY_FORGET_MS - HISTORY_FREE_MS);
        this.#freeSlot(pending);
        this.#pump();
      }, HISTORY_FREE_MS - HISTORY_LATE_MS);
      this.#pump();
    }, HISTORY_LATE_MS);
    this.#pending.set(requestId, pending);
    return true;
  }

  #settle(requestId: bigint): void {
    const pending = this.#pending.get(requestId);
    if (!pending) return;
    this.clock.clearTimeout(pending.timer);
    this.#pending.delete(requestId);
    this.#freeSlot(pending);
  }

  #freeSlot(pending: PendingCapture): void {
    if (!pending.holdsSlot) return;
    pending.holdsSlot = false;
    this.scrolls.release(this, true);
  }

  #cancelScroll(): void {
    for (const requestId of [...this.#pending.keys()]) this.#settle(requestId);
  }

  #forgetRows(): void {
    this.#rows.reset();
    this.#epoch++;
    this.#warmed = false;
  }

  followLive(): void {
    if (!this.#pos) return;
    this.#pos = 0;
    this.history.set(null);
    this.flushSize();
  }

  /** Whole lines above live of the reading position; 0 on the live screen. */
  get historyOff(): number {
    return this.#pos ? Math.ceil(this.#pos - 1e-6) : 0;
  }

  /** The exact reading position, in lines above live. */
  get position(): number {
    return this.#pos;
  }
}
