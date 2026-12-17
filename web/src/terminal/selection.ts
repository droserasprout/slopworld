//! Cell-based selection and copy. The row parser supplies occupied columns and
//! cluster boundaries. Selection across unavailable rows cannot be copied.

import { type Frame, shownLine, shownRowCount } from "./frames";
import { isNarrowRun, parseLine, type Run } from "./sgr";
import { defaultTheme } from "./theme";

export interface Cell {
  readonly col: number;
  readonly row: number;
}

interface Glyph {
  readonly col: number;
  readonly end: number;
  readonly text: string;
  readonly url: string | null;
}

export interface RowRange {
  readonly start: number;
  readonly end: number;
}

export type SelectionMode = "cell" | "word" | "line";

/** Row `i` of a viewport or collected buffer is bottom-relative row `i - off`. */
type Rows = Pick<Frame, "cols" | "off" | "rows" | "lines" | "shift" | "below">;

/** A daemon cluster stays together even when hit on a continuation column. */
export function rowGlyphs(line: string, cols: number): (Glyph | undefined)[] {
  const cells = new Array<Glyph | undefined>(cols);
  const place = (run: Run, col: number, width: number, text: string) => {
    const glyph = { col, end: Math.min(cols, col + width), text, url: run.url };
    if (col >= 0 && col < cols) cells.fill(glyph, col, glyph.end);
  };
  for (const run of parseLine(line, defaultTheme)) {
    if (!isNarrowRun(run)) {
      place(run, run.col, run.cells, run.text);
      continue;
    }
    let col = run.col;
    for (const text of run.text) place(run, col++, 1, text);
  }
  return cells;
}

const isWordGlyph = (text: string) => /^[\p{L}\p{N}\p{M}_]/u.test(text);

/** Columns up to the last non-blank glyph. */
export function contentColumns(line: string, cols: number): number {
  const cells = rowGlyphs(line, cols);
  let n = cells.length;
  while (n > 0 && (cells[n - 1]?.text ?? " ") === " ") n--;
  return n;
}

function bounds(line: string, col: number, cols: number, mode: SelectionMode): RowRange {
  if (mode === "line") return { start: 0, end: cols };
  const cells = rowGlyphs(line, cols);
  const glyph = cells[col];
  let start = glyph?.col ?? col;
  let end = glyph?.end ?? col + 1;
  if (mode === "word") {
    // A word, or the run of identical characters a non-word cell sits in.
    const anchor = glyph?.text ?? " ";
    const word = isWordGlyph(anchor);
    const same = (at: number) => {
      const text = cells[at]?.text ?? " ";
      return word ? isWordGlyph(text) : text === anchor;
    };
    const length = contentColumns(line, cols);
    while (start > 0 && same(start - 1)) start = cells[start - 1]?.col ?? start - 1;
    while (end < length && same(end)) end = cells[end]?.end ?? end + 1;
  }
  return { start, end };
}

function copyRow(line: string, cols: number, range: RowRange): string {
  const cells = rowGlyphs(line, cols);
  let out = "";
  for (let col = range.start; col < range.end; ) {
    const glyph = cells[col];
    out += glyph?.text ?? " ";
    col = glyph?.end ?? col + 1;
  }
  return out.trimEnd();
}

export class Selection {
  readonly #rows = new Map<number, string>();
  readonly #anchor: { row: number; range: RowRange };
  #focus: { row: number; range: RowRange };
  #extended: boolean;

  constructor(
    frame: Rows,
    cell: Cell,
    private readonly mode: SelectionMode,
  ) {
    this.#remember(frame);
    this.#anchor = this.#point(frame, cell);
    this.#focus = this.#anchor;
    this.#extended = mode !== "cell";
    this.cols = frame.cols;
  }

  readonly cols: number;

  /**
   * Whole lines from bottom-relative row `from` through `to`. Rows not in `rows` are
   * selected too, but the selection cannot be copied until they are known.
   */
  static lines(rows: Rows, from: number, to: number): Selection {
    const selection = new Selection(rows, { row: from + rows.off, col: 0 }, "line");
    selection.extend(rows, { row: to + rows.off, col: rows.cols - 1 });
    return selection;
  }

  #point(frame: Rows, cell: Cell) {
    return {
      row: cell.row - frame.off,
      range: bounds(shownLine(frame, cell.row) ?? "", cell.col, frame.cols, this.mode),
    };
  }

  #remember(frame: Rows): void {
    const count = shownRowCount(frame);
    for (let row = 0; row < count; row++) {
      const line = shownLine(frame, row);
      if (line !== undefined) this.#rows.set(row - frame.off, line);
    }
  }

  extend(frame: Rows, cell: Cell): void {
    if (frame.cols !== this.cols) return;
    this.#remember(frame);
    this.#focus = this.#point(frame, cell);
    this.#extended ||= this.#anchor.row !== this.#focus.row || this.#anchor.range.start !== this.#focus.range.start;
  }

  /** Update bottom-relative coordinates when new rows enter history. */
  shift(lines: number): void {
    if (!lines) return;
    this.#anchor.row -= lines;
    if (this.#focus !== this.#anchor) this.#focus.row -= lines;
    const entries = [...this.#rows];
    this.#rows.clear();
    for (const [row, line] of entries) this.#rows.set(row - lines, line);
  }

  #ordered() {
    const a = this.#anchor;
    const b = this.#focus;
    return a.row < b.row || (a.row === b.row && a.range.start <= b.range.start) ? ([a, b] as const) : ([b, a] as const);
  }

  range(row: number): RowRange | undefined {
    if (!this.#extended) return;
    const [first, last] = this.#ordered();
    if (row < first.row || row > last.row) return;
    return { start: row === first.row ? first.range.start : 0, end: row === last.row ? last.range.end : this.cols };
  }

  /** A changed live row invalidates the selection; pinned history stays readable. */
  matches(frame: Frame): boolean {
    if (frame.cols !== this.cols) return false;
    const count = shownRowCount(frame);
    for (let i = 0; i < count; i++) {
      const line = shownLine(frame, i);
      const row = i - frame.off;
      const selected = this.#rows.get(row);
      if (line !== undefined && selected !== undefined && selected !== line && this.range(row)) return false;
    }
    return true;
  }

  copy(): string | null {
    if (!this.#extended) return null;
    const [first, last] = this.#ordered();
    const text: string[] = [];
    for (let row = first.row; row <= last.row; row++) {
      const line = this.#rows.get(row);
      if (line === undefined) return null;
      text.push(copyRow(line, this.cols, this.range(row)!));
    }
    return text.join("\n");
  }
}
