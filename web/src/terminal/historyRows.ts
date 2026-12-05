//! History rows indexed in one stable coordinate space, ported from the mod's
//! `TerminalHistory` and `ScreenBuf.LiveShift`.
//!
//! Live row `r` has global row `r`; the history line `k` above the live top has global
//! row `-k`. When output scrolls the screen, every old row moves down by the number of
//! rows that entered at the bottom: `origin` absorbs that, so keys never move. Daemon
//! history replies are overlapping viewport snapshots; indexing their rows lets one
//! prefetched reply serve many local scroll positions.
//!
//! The scroll amount comes from the daemon: each frame carries the count of rows that
//! had scrolled into history when its rows were read, so two frames' difference is
//! exact, at the scrollback limit too and for a capture taken after the live frame.

import type { Frame } from "./frames";

/** Rows that scrolled into history between two consecutive live frames. */
export function liveShift(previous: Frame | null, next: Frame): number {
  if (!previous || next.off !== 0 || next.seq <= previous.seq || previous.altScreen || next.altScreen) return 0;
  // The count only falls for a new emulator; treat it like lost history.
  return next.scrolled >= previous.scrolled ? next.scrolled - previous.scrolled : Number.MAX_SAFE_INTEGER;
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
   * capture and the current live frame: `off` belongs to capture time. It is negative
   * for a capture newer than the live frame; its rows below the live top wait for it.
   */
  add(frame: Frame, current: boolean, captureShift: number): void {
    if (!this.#same(frame)) return;
    this.#index(frame, frame.off + captureShift, current);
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
