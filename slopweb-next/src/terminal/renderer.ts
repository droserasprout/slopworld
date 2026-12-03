//! Canvas painter for daemon frames.
//!
//! Glyphs are placed individually on the cell grid so font advances cannot drift.
//! Only rows whose text changed, plus the old and new cursor rows, are repainted.
//! Geometry, font, theme or view changes repaint everything.

import type { Frame } from "./frames";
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
  #paintedCursor: { x: number; y: number } | null = null;
  #paintedFrame: Frame | null = null;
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

  setFont(font: FontSpec): void {
    this.#font = font;
    this.#metrics = this.#measure();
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

  paint(frame: Frame, showCursor: boolean): void {
    this.#ensureSize(frame.cols, frame.rows);
    const ctx = this.#ctx;
    ctx.setTransform(this.#dpr, 0, 0, this.#dpr, 0, 0);
    ctx.textBaseline = "alphabetic";

    const previous = this.#paintedFrame;
    const full = this.#full || !previous || previous.cols !== frame.cols || previous.rows !== frame.rows;
    const cursor = showCursor && frame.off === 0 ? { x: frame.cx, y: frame.cy } : null;
    const dirty = new Set<number>();
    for (let row = 0; row < frame.rows; row++) {
      if (full || this.#painted[row] !== frame.lines[row]) dirty.add(row);
    }
    if (this.#paintedCursor) dirty.add(this.#paintedCursor.y);
    if (cursor) dirty.add(cursor.y);

    for (const row of dirty) {
      if (row < 0 || row >= frame.rows) continue;
      this.#paintRow(row, frame.lines[row] ?? "", frame.cols);
    }
    if (cursor && cursor.y < frame.rows) this.#paintCursor(frame, cursor.x, cursor.y);

    this.#painted = frame.lines;
    this.#paintedCursor = cursor;
    this.#paintedFrame = frame;
    this.#full = false;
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

  #paintRow(row: number, line: string, cols: number): void {
    const ctx = this.#ctx;
    const { width: cw, height: ch } = this.#metrics;
    const y = row * ch;
    ctx.fillStyle = css(this.#theme.bg);
    ctx.fillRect(0, y, cols * cw, ch);
    const runs = this.#runs(line);
    for (const run of runs) {
      if (!run.bg) continue;
      ctx.fillStyle = css(run.bg);
      ctx.fillRect(run.col * cw, y, run.cells * cw, ch);
    }
    ctx.save();
    ctx.beginPath();
    ctx.rect(0, y, cols * cw, ch);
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
    const advance = ctx.measureText(glyph).width;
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
    const left = (wide ? under.col : cx) * cw;
    const width = (wide ? under.cells : 1) * cw;
    const top = cy * ch;
    ctx.fillStyle = css(this.#theme.cursor);
    switch (frame.cursorShape) {
      case 1: // underline
        ctx.fillRect(left, top + ch - 2, width, 2);
        return;
      case 2: // beam
        ctx.fillRect(left, top, 2, ch);
        return;
      default: {
        // A block cursor is a reversed cell: put the glyph back over it.
        ctx.fillRect(left, top, width, ch);
        if (!under) return;
        const glyph = wide ? under.text : glyphAt(under, cx);
        if (!glyph || glyph === " ") return;
        ctx.fillStyle = css(this.#theme.cursorText);
        ctx.font = this.#fontString(under.bold);
        this.#fillGlyph(glyph, left, top + baseline, width);
      }
    }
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
    const height = Math.ceil((ascent + descent) * 1.1);
    const baseline = Math.round((height - (ascent + descent)) / 2 + ascent);
    return { width, height, baseline };
  }
}

function glyphAt(run: Run, col: number): string {
  let at = 0;
  for (let n = run.col; n < col && at < run.text.length; n++) at += scalarUnits(run.text, at);
  return run.text.slice(at, at + scalarUnits(run.text, at));
}
