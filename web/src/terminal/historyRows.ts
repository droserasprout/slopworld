//! History rows indexed in one stable coordinate space, ported from the mod's
//! `TerminalHistory` and `ScreenBuf.LiveShift`.
//!
//! Live row `r` has global row `r`; the history line `k` above the live top has global
//! row `-k`. When output scrolls the screen, every old row moves down by the number of
//! rows that entered at the bottom: `origin` absorbs that, so keys never move. Daemon
//! history replies are overlapping viewport snapshots; indexing their rows lets one
//! prefetched reply serve many local scroll positions.
//!
//! The scroll amount comes from the live frames. Below the daemon's scrollback limit
//! the history extent says exactly how far the screen scrolled. Once the scrollback
//! is full its extent stops growing, so an overlap between consecutive screens stands
//! in for it, and only an actual scroll (never a repaint) moves the coordinates.

import type { Frame } from "./frames";

/** Rows that scrolled into history between two consecutive live frames. */
export function liveShift(previous: Frame | null, next: Frame, scrollbackLimit: number | undefined): number {
  if (!previous || next.off !== 0 || next.seq <= previous.seq || previous.altScreen || next.altScreen) return 0;
  const historyShift = next.history > previous.history ? next.history - previous.history : 0;
  // Before the limit the extent is authoritative, even unchanged: a TUI repaint can match
  // a suffix of blank or prompt rows without scrolling.
  if (scrollbackLimit === undefined || next.history < scrollbackLimit) return historyShift;
  return Math.max(historyShift, verticalShift(previous.lines, next.lines, previous.rows, next.rows, previous.cy));
}

/**
 * How far the screen scrolled, from the old rows' tail reappearing at the new top
 * (`ScreenBuf.VerticalShift`). Precise for small shifts; a burst that scrolls a whole
 * screen leaves no overlap and reads as 0.
 */
export function verticalShift(before: readonly string[], after: readonly string[], beforeRows: number,
  afterRows: number, beforeCy: number): number {
  if (beforeRows < 2 || beforeRows !== afterRows || before.length !== after.length || before.length < beforeRows ||
      beforeCy < beforeRows - 1 || before[beforeRows - 1] === after[afterRows - 1]) return 0;
  // A real scroll changes some row above the bottom; an edit to a repeated line
  // ("", for example) would otherwise look like one.
  let changedAbove = false;
  for (let row = 0; row < afterRows - 1; row++) {
    if (before[row] !== after[row]) {
      changedAbove = true;
      break;
    }
  }
  if (!changedAbove) return 0;
  // Longest old suffix equal to a new prefix (KMP over rows).
  const prefix = new Array<number>(beforeRows).fill(0);
  let matched = 0;
  for (let row = 1; row < beforeRows; row++) {
    while (matched > 0 && after[row] !== after[matched]) matched = prefix[matched - 1]!;
    if (after[row] === after[matched]) matched++;
    prefix[row] = matched;
  }
  matched = 0;
  // Skip the old first row: a zero shift is not a scroll.
  for (let row = 1; row < beforeRows; row++) {
    while (matched > 0 && before[row] !== after[matched]) matched = prefix[matched - 1]!;
    if (before[row] === after[matched]) matched++;
  }
  return matched === 0 ? 0 : beforeRows - matched;
}

export class HistoryRows {
  readonly #lines = new Map<number, string>();
  #origin = 0;
  #viewport: { cols: number; rows: number; alt: boolean } | null = null;

  constructor(private readonly maxHistory: () => number) {}

  get size(): number {
    return this.#lines.size;
  }

  reset(): void {
    this.#lines.clear();
    this.#origin = 0;
    this.#viewport = null;
  }

  #key(global: number): number {
    return global + this.#origin;
  }

  #same(frame: Frame): boolean {
    const viewport = this.#viewport;
    return !!viewport && viewport.cols === frame.cols && viewport.rows === frame.rows && viewport.alt === frame.altScreen;
  }

  line(global: number): string | undefined {
    return this.#lines.get(this.#key(global));
  }

  /**
   * Follow a new live frame that scrolled by `shift` rows. Returns false when the
   * coordinates could not be kept (new viewport, cleared history, huge burst).
   */
  updateLive(live: Frame, previous: Frame | null, shift: number): boolean {
    if (!this.#same(live) || (previous && live.history < previous.history) || shift >= this.maxHistory() + live.rows) {
      this.reset();
      this.#viewport = { cols: live.cols, rows: live.rows, alt: live.altScreen };
      this.#index(live, 0, true);
      return false;
    }
    if (shift > 0) {
      // A TUI may rewrite its prompt before scrolling between frames: the old live
      // rows are no evidence of what entered history. Leave holes for captures.
      for (let row = 0; row < Math.min(shift, live.rows); row++) this.#lines.delete(this.#key(row));
      this.#origin += shift;
      for (let delta = 1; delta <= shift; delta++) this.#lines.delete(this.#key(-this.maxHistory() - delta));
    }
    this.#index(live, 0, true);
    return true;
  }

  /**
   * Index a history reply. `captureShift` is how far the screen scrolled between the
   * capture and the current live frame: `off` belongs to capture time.
   */
  add(frame: Frame, current: boolean, captureShift: number): void {
    if (!this.#same(frame)) return;
    this.#index(frame, Math.max(0, frame.off + captureShift), current);
  }

  #index(frame: Frame, off: number, includeLive: boolean): void {
    const max = this.maxHistory();
    frame.lines.forEach((line, row) => {
      const global = row - off;
      // A delayed reply's live tail may since have been rewritten and scrolled.
      if (!includeLive && (global >= 0 || row >= frame.off)) return;
      if (global < -max || global >= frame.rows) return;
      this.#lines.set(this.#key(global), line);
    });
  }

  /**
   * Whether the rows of a view at `off` (plus the row below it) are all known, or
   * `coming`: already asked for.
   */
  covers(off: number, rows: number, extraRow: boolean, coming?: (global: number) => boolean): boolean {
    return this.firstMissing(-off, -off + rows + (extraRow ? 1 : 0), coming) === undefined;
  }

  /** First unknown global row in [from, to); live rows are always known. */
  firstMissing(from: number, to: number, coming?: (global: number) => boolean): number | undefined {
    for (let global = from; global < Math.min(to, 0); global++) {
      if (!this.#lines.has(this.#key(global)) && !coming?.(global)) return global;
    }
  }

  /**
   * The next capture to ask for ahead of `target` (`PrefetchOffset`): half-screen
   * windows on stable boundaries, up to sixteen of them, about eight screens. Stable
   * boundaries keep a touchpad from asking for nearly identical captures every row.
   */
  prefetchOffset(target: number, rows: number, up: boolean, max: number,
    coming?: (global: number) => boolean): number | undefined {
    max = Math.max(0, Math.min(this.maxHistory(), max));
    if (!max) return;
    const span = Math.max(1, Math.floor(rows / 2));
    target = Math.max(0, Math.min(max, target));
    const boundary = up ? Math.floor(target / span) * span : Math.ceil(target / span) * span;
    for (let step = 1; step <= 16; step++) {
      const offset = up ? Math.min(max, boundary + step * span) : Math.max(1, boundary - step * span);
      if (!this.covers(offset, rows, false, coming)) return offset;
      if (up ? offset === max : offset === 1) break;
    }
  }
}
