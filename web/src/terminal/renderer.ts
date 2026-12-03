//! Canvas painter for daemon frames.
//!
//! Glyphs are placed individually on the cell grid so font advances cannot drift.
//! Only rows whose text changed, plus the old and new cursor rows, are repainted.
//! Geometry, font, theme or view changes repaint everything.

import type { Frame } from "./frames";
import type { RowRange } from "./selection";
import { isNarrowRun, parseLine, scalarUnits, type Run } from "./sgr";
import { css, type Theme } from "./theme";

export interface CellMetrics {
  /** CSS pixels. */
  readonly width: number;
  readonly height: number;
  readonly baseline: number;
}

export interface FontSpec {
  readonly family: string;
  /** CSS pixels. */
  readonly size: number;
  readonly lineHeight?: number;
}

const PARSE_CACHE_LIMIT = 4096;

export class TerminalRenderer {
  readonly #canvas: HTMLCanvasElement;
  readonly #ctx: CanvasRenderingContext2D;
  #theme: Theme;
  #font: FontSpec;
  #metrics: CellMetrics;
  #dpr = 1;
  #painted: readonly string[] = [];
  #paintedCursor: { x: number; y: number; shape: number } | null = null;
  #paintedSelection: ReadonlyMap<number, RowRange> = new Map();
  readonly #advances = new Map<string, number>();
  #paintedFrame: Frame | null = null;
  #paintedShift = 0;
  #full = true;
  readonly #parsed = new Map<string, Run[]>();

  constructor(canvas: HTMLCanvasElement, theme: Theme, font: FontSpec) {
    this.#canvas = canvas;
    const ctx = canvas.getContext("2d", { alpha: false });
    if (!ctx) throw new Error("2D canvas unavailable");
    this.#ctx = ctx;
    this.#theme = theme;
    this.#font = font;
    this.#metrics = this.#measure();
  }

  get metrics(): CellMetrics {
    return this.#metrics;
  }

  setTheme(theme: Theme): void {
    if (this.#theme === theme) return;
    this.#theme = theme;
    this.#parsed.clear();
    this.#full = true;
  }

  setFont(font: FontSpec): void {
    this.#font = font;
    this.#metrics = this.#measure();
    this.#advances.clear();
    this.#full = true;
  }

  /** Grid that fits a CSS-pixel box. */
  fit(width: number, height: number): { cols: number; rows: number } {
    return {
      cols: Math.max(1, Math.floor(width / this.#metrics.width)),
      rows: Math.max(1, Math.floor(height / this.#metrics.height)),
    };
  }

  /** Size the backing store to the frame's grid at the current device pixel ratio. */
  #ensureSize(cols: number, rows: number): void {
    const dpr = globalThis.devicePixelRatio || 1;
    const width = Math.ceil(cols * this.#metrics.width * dpr);
    const height = Math.ceil(rows * this.#metrics.height * dpr);
    if (this.#canvas.width !== width || this.#canvas.height !== height || this.#dpr !== dpr) {
      this.#canvas.width = width;
      this.#canvas.height = height;
      this.#canvas.style.width = `${width / dpr}px`;
      this.#canvas.style.height = `${height / dpr}px`;
      this.#dpr = dpr;
      this.#full = true;
    }
  }

  paint(
    frame: Frame,
    showCursor: boolean,
    selected?: (row: number) => RowRange | undefined,
    selectionColor = "",
  ): void {
    this.#ensureSize(frame.cols, frame.rows);
    const ctx = this.#ctx;
    ctx.setTransform(this.#dpr, 0, 0, this.#dpr, 0, 0);
    ctx.textBaseline = "alphabetic";

    const previous = this.#paintedFrame;
    // A history view between lines moves every row by the same fraction.
    const shift = frame.shift ?? 0;
    const full = this.#full || !previous || previous.cols !== frame.cols || previous.rows !== frame.rows ||
      shift !== this.#paintedShift || (shift > 0 && previous.below !== frame.below);
    const lift = shift * this.#metrics.height;
    const cursor = showCursor && frame.off === 0 && frame.cx < frame.cols && frame.cy < frame.rows
      ? { x: frame.cx, y: frame.cy, shape: frame.cursorShape }
      : null;
    const oldCursor = this.#paintedCursor;
    const dirty = new Set<number>();
    const ranges = new Map<number, RowRange>();
    for (let row = 0; row < frame.rows; row++) {
      const range = selected?.(row - frame.off);
      if (range) ranges.set(row, range);
      const old = this.#paintedSelection.get(row);
      if (full || this.#painted[row] !== frame.lines[row] || old?.start !== range?.start || old?.end !== range?.end) {
        dirty.add(row);
      }
    }
    if (oldCursor?.x !== cursor?.x || oldCursor?.y !== cursor?.y || oldCursor?.shape !== cursor?.shape) {
      if (oldCursor) dirty.add(oldCursor.y);
      if (cursor) dirty.add(cursor.y);
    }

    for (const row of dirty) {
      if (row >= frame.rows) continue;
      this.#paintRow(row, frame.lines[row] ?? "", frame.cols, lift, selectionColor ? ranges.get(row) : undefined, selectionColor);
    }
    if (shift > 0) {
      const range = selectionColor ? selected?.(frame.rows - frame.off) : undefined;
      this.#paintRow(frame.rows, frame.below ?? "", frame.cols, lift, range, selectionColor);
    }
    if (cursor && dirty.has(cursor.y)) this.#paintCursor(frame, cursor.x, cursor.y);

    this.#painted = frame.lines;
    this.#paintedCursor = cursor;
    this.#paintedSelection = ranges;
    this.#paintedFrame = frame;
    this.#paintedShift = shift;
    this.#full = false;
  }

  clear(): void {
    this.#canvas.width = 0;
    this.#canvas.height = 0;
    this.#full = true;
  }

  invalidate(): void {
    this.#full = true;
  }

  #runs(line: string): Run[] {
    let runs = this.#parsed.get(line);
    if (!runs) {
      runs = parseLine(line, this.#theme);
      if (this.#parsed.size >= PARSE_CACHE_LIMIT) this.#parsed.delete(this.#parsed.keys().next().value!);
      this.#parsed.set(line, runs);
    }
    return runs;
  }

  /** A CSS-pixel coordinate on the nearest device pixel, so rows meet without seams. */
  #snap(value: number): number {
    return Math.round(value * this.#dpr) / this.#dpr;
  }

  /**
   * One row: background, run backgrounds, the selection over them, then the glyphs, so
   * selected text stays readable (`DrawSelection` tints rather than covers).
   */
  #paintRow(row: number, line: string, cols: number, lift = 0, range?: RowRange, selectionColor = ""): void {
    const ctx = this.#ctx;
    const { width: cw, height: ch } = this.#metrics;
    const y = row * ch - lift;
    const top = this.#snap(y);
    const bottom = this.#snap(y + ch);
    const left = (col: number) => this.#snap(col * cw);
    ctx.fillStyle = css(this.#theme.bg);
    ctx.fillRect(0, top, left(cols), bottom - top);
    const runs = this.#runs(line);
    for (const run of runs) {
      if (!run.bg) continue;
      ctx.fillStyle = css(run.bg);
      ctx.fillRect(left(run.col), top, left(run.col + run.cells) - left(run.col), bottom - top);
    }
    if (range && selectionColor) {
      ctx.fillStyle = selectionColor;
      ctx.fillRect(left(range.start), top, left(range.end) - left(range.start), bottom - top);
    }
    ctx.save();
    ctx.beginPath();
    ctx.rect(0, top, left(cols), bottom - top);
    ctx.clip();
    for (const run of runs) this.#paintRunText(run, y, run.fg);
    ctx.restore();
  }

  #paintRunText(run: Run, y: number, color: Theme["fg"]): void {
    const ctx = this.#ctx;
    const { width: cw, baseline } = this.#metrics;
    ctx.fillStyle = css(color);
    ctx.font = this.#fontString(run.bold);
    if (isNarrowRun(run)) {
      let col = run.col;
      for (let i = 0; i < run.text.length; ) {
        const units = scalarUnits(run.text, i);
        const glyph = run.text.slice(i, i + units);
        if (glyph !== " ") this.#fillGlyph(glyph, col * cw, y + baseline, cw);
        col++;
        i += units;
      }
      return;
    }
    // One wide glyph or cluster spanning `cells`.
    this.#fillGlyph(run.text.normalize("NFC"), run.col * cw, y + baseline, run.cells * cw);
  }

  /** Draw within `room` pixels, shrinking uniformly when the font's advance is wider. */
  #fillGlyph(glyph: string, x: number, y: number, room: number): void {
    const ctx = this.#ctx;
    const key = ctx.font + "\0" + glyph;
    let advance = this.#advances.get(key);
    if (advance === undefined) {
      advance = ctx.measureText(glyph).width;
      if (this.#advances.size >= PARSE_CACHE_LIMIT) this.#advances.delete(this.#advances.keys().next().value!);
      this.#advances.set(key, advance);
    }
    if (advance <= room + 0.5) {
      ctx.fillText(glyph, x, y);
      return;
    }
    const scale = room / advance;
    ctx.save();
    ctx.translate(x, y);
    ctx.scale(scale, scale);
    ctx.fillText(glyph, 0, 0);
    ctx.restore();
  }

  #paintCursor(frame: Frame, cx: number, cy: number): void {
    const ctx = this.#ctx;
    const { width: cw, height: ch, baseline } = this.#metrics;
    const runs = this.#runs(frame.lines[cy] ?? "");
    const under = runs.find((run) => cx >= run.col && cx < run.col + run.cells);
    const wide = under && !isNarrowRun(under);
    const col = wide ? under.col : cx;
    const cells = wide ? under.cells : 1;
    // The row's own device-pixel edges: an unsnapped edge at a fractional scale
    // antialiases into the neighbouring row, which a blink does not repaint, and
    // leaves a hairline there.
    const y = cy * ch;
    const top = this.#snap(y);
    const bottom = this.#snap(y + ch);
    const left = this.#snap(col * cw);
    const right = this.#snap((col + cells) * cw);
    const line = Math.max(1 / this.#dpr, this.#snap(2));
    ctx.save();
    ctx.beginPath();
    ctx.rect(left, top, right - left, bottom - top);
    ctx.clip();
    ctx.fillStyle = css(this.#theme.cursor);
    switch (frame.cursorShape) {
      case 1: // underline
        ctx.fillRect(left, bottom - line, right - left, line);
        break;
      case 2: // beam
        ctx.fillRect(left, top, line, bottom - top);
        break;
      default: {
        // A block cursor is a reversed cell: put the glyph back over it.
        ctx.fillRect(left, top, right - left, bottom - top);
        if (!under) break;
        const glyph = wide ? under.text : glyphAt(under, cx);
        if (!glyph || glyph === " ") break;
        ctx.fillStyle = css(this.#theme.cursorText);
        ctx.font = this.#fontString(under.bold);
        this.#fillGlyph(glyph, col * cw, y + baseline, cells * cw);
      }
    }
    ctx.restore();
  }

  #fontString(bold: boolean): string {
    return `${bold ? "bold " : ""}${this.#font.size}px ${this.#font.family}`;
  }

  #measure(): CellMetrics {
    const ctx = this.#ctx;
    ctx.font = this.#fontString(false);
    const sample = ctx.measureText("M");
    const width = Math.max(1, sample.width);
    const ascent = sample.fontBoundingBoxAscent || this.#font.size * 0.8;
    const descent = sample.fontBoundingBoxDescent || this.#font.size * 0.2;
    const height = Math.ceil((ascent + descent) * (this.#font.lineHeight ?? 1.1));
    const baseline = Math.round((height - (ascent + descent)) / 2 + ascent);
    return { width, height, baseline };
  }
}

function glyphAt(run: Run, col: number): string {
  let at = 0;
  for (let n = run.col; n < col && at < run.text.length; n++) at += scalarUnits(run.text, at);
  return run.text.slice(at, at + scalarUnits(run.text, at));
}
