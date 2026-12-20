//! Screen frames and live row-delta expansion.
//!
//! The daemon sends a delta only against the previous live frame of the same pane on
//! the same socket. A live frame has `off == 0`, no `request_id`, and a name. Any
//! mismatch means the stream is desynchronized; the hub closes the socket so a
//! reconnect restores complete frames.

import type { InputTiming, ScreenView } from "../protocol/gen/slopworld_pb";

export interface Frame {
  readonly name: string;
  readonly seq: bigint;
  readonly cols: number;
  readonly rows: number;
  readonly cx: number;
  readonly cy: number;
  readonly cursorShape: number;
  readonly cursorBlink: boolean;
  readonly appMouse: boolean;
  readonly appDrag: boolean;
  readonly inputTimings: readonly InputTiming[];
  readonly altScreen: boolean;
  readonly title: string;
  /** Scrollback lines available above the live screen. */
  readonly history: number;
  /**
   * Rows scrolled into history when these rows were read: the difference between two
   * frames is how far the screen moved between them, past the scrollback limit too.
   */
  readonly scrolled: number;
  /** History offset this frame shows; 0 is the live screen. */
  readonly off: number;
  readonly requestId: bigint;
  readonly lines: readonly string[];
  /**
   * A history view between whole lines: the rows are drawn this fraction of a line
   * higher, and `below` fills the row that slides in under the last one.
   */
  readonly shift?: number;
  readonly below?: string;
}

type ShownRows = Pick<Frame, "rows" | "lines" | "shift" | "below">;

/** Rows intersecting the viewport, including the bottom strip between whole lines. */
export function shownRowCount(frame: ShownRows): number {
  return frame.rows + ((frame.shift ?? 0) > 0 && frame.below !== undefined ? 1 : 0);
}

export function shownLine(frame: ShownRows, row: number): string | undefined {
  if (row < frame.rows) return frame.lines[row];
  if (row < shownRowCount(frame)) return frame.below;
}

export class DeltaError extends Error {}

function isLive(view: ScreenView): boolean {
  return view.off === 0 && view.requestId === 0n && view.name.length > 0;
}

/** Shift retained rows up by `shift` (vacated rows are empty), then replace changed rows. */
export function applyDelta(
  before: readonly string[],
  shift: number,
  deltaRows: readonly number[],
  lines: readonly string[],
): string[] {
  if (deltaRows.length !== lines.length) throw new DeltaError("screen delta rows and lines differ in length");
  const rows = before.length;
  const after = new Array<string>(rows);
  for (let row = 0; row < rows; row++) after[row] = row + shift < rows ? (before[row + shift] ?? "") : "";
  deltaRows.forEach((row, i) => {
    if (row >= rows) throw new DeltaError(`screen delta row ${row} outside ${rows} rows`);
    after[row] = lines[i] ?? "";
  });
  return after;
}

/** Per-socket live baselines: expand every live frame on the socket, shown or not. */
export class LiveDeltas {
  readonly #baselines = new Map<string, { seq: bigint; lines: readonly string[] }>();

  /** Complete lines for a screen event; throws `DeltaError` on a desynchronized delta. */
  expand(view: ScreenView): readonly string[] {
    if (!isLive(view)) return view.lines;
    let lines: readonly string[];
    if (view.baseSeq === undefined) {
      lines = view.lines;
    } else {
      const baseline = this.#baselines.get(view.name);
      if (!baseline) throw new DeltaError(`screen delta for ${view.name} has no baseline`);
      if (baseline.seq !== view.baseSeq)
        throw new DeltaError(`screen delta for ${view.name} expects ${view.baseSeq}, have ${baseline.seq}`);
      lines = applyDelta(baseline.lines, view.shift, view.deltaRows, view.lines);
    }
    this.#baselines.set(view.name, { seq: view.seq, lines });
    return lines;
  }

  /**
   * Forgets the baselines of names `keep` rejects. Only safe for names no delta can
   * still target: the daemon starts every (re)subscription with a complete frame.
   */
  retain(keep: (name: string) => boolean): void {
    for (const name of [...this.#baselines.keys()]) if (!keep(name)) this.#baselines.delete(name);
  }
}

export function toFrame(view: ScreenView, lines: readonly string[], previous?: Frame): Frame {
  return {
    name: view.name,
    seq: view.seq,
    cols: view.cols ?? previous?.cols ?? 80,
    rows: view.rows ?? previous?.rows ?? lines.length,
    cx: view.cx,
    cy: view.cy,
    cursorShape: view.cursorShape,
    cursorBlink: view.cursorBlink ?? previous?.cursorBlink ?? false,
    appMouse: view.appMouse,
    appDrag: view.appDrag,
    inputTimings: view.inputTimings,
    altScreen: view.altScreen,
    title: view.title,
    history: view.history ?? previous?.history ?? 0,
    scrolled: Number(view.scrolled),
    off: view.off,
    requestId: view.requestId,
    lines,
  };
}
