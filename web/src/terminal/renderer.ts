//! Canvas painter for daemon frames.
//!
//! Glyphs are placed individually on the cell grid so font advances cannot drift.
//! Only rows whose text changed, plus the old and new cursor rows, are repainted.
//! Geometry, font or theme changes repaint everything.
//!
//! Rows are painted into an offscreen layer one row taller than the screen (the row
//! below a history view between lines). Every row is the same whole number of device
//! pixels tall (the pitch; the CSS cell height is derived from it), so at a fractional
//! device pixel ratio rows still line up. The layer is a ring of row slots: crossing
//! whole rows, by a history scroll or by `scrolled` live output, rotates the ring's
//! origin and paints only the new rows, without copying a pixel. Glyph painting is the
//! expensive part, and a scroll that repainted every glyph each frame could not keep up
//! with a wheel; on a software canvas even moving rows inside the layer cost more than
//! it saved. A fractional history scroll only offsets the composite.
//! A history view pinned under streaming output keeps its rows: nothing moves or repaints.
//!
//! The composite copies only the bands of rows painted this frame, unless the ring
//! rotated or the offset changed. A hidden pane `release`s its surfaces and caches; the
//! next paint rebuilds them.

import { type Frame, shownLine } from "./frames";
import { liveShift } from "./historyRows";
import type { RowRange } from "./selection";
import { isNarrowRun, parseLine, type Run, scalarUnits } from "./sgr";
import { css, type Theme } from "./theme";

export interface CellMetrics {
  /** CSS pixels. The height is a whole number of device pixels at the current scale. */
  readonly width: number;
  readonly height: number;
  readonly baseline: number;
}

/** The font's own cell in CSS pixels, before the row is fitted to device pixels. */
interface FontCell {
  readonly width: number;
  readonly height: number;
  readonly ascent: number;
  readonly descent: number;
}

export interface FontSpec {
  readonly family: string;
  /** The family list for emoji presentation: color emoji faces before `family`. */
  readonly emoji?: string;
  /** CSS pixels. */
  readonly size: number;
  readonly lineHeight?: number;
  /** Join glyphs the font ligates; off unless set. Joined runs still advance one cell per character. */
  readonly ligatures?: boolean;
}

const PARSE_CACHE_LIMIT = 4096;
const EMOJI_REQUEST = /\u200d|\ufe0f|\u20e3|\p{Emoji_Modifier}|\p{Regional_Indicator}{2}|[\u{e0020}-\u{e007f}]/u;
const EMOJI_DEFAULT = /^\p{Emoji_Presentation}/u;

/**
 * Whether a glyph or cluster asks for emoji presentation: a selector, joiner, keycap,
 * skin tone, flag pair or tag sequence, or an emoji-default base without VS15.
 * Text-default symbols such as `↔` stay on the terminal font.
 */
export function wantsEmoji(glyph: string): boolean {
  if (glyph.includes("\ufe0e")) return false;
  return EMOJI_REQUEST.test(glyph) || EMOJI_DEFAULT.test(glyph);
}
const PRINTABLE_ASCII = /^[\x20-\x7e]*$/;

type Layer = HTMLCanvasElement | OffscreenCanvas;
type LayerContext = CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D;

function createLayer(): Layer {
  return typeof OffscreenCanvas === "function" ? new OffscreenCanvas(1, 1) : document.createElement("canvas");
}

/** Device-pixel top of layer row `row`: rows meet on whole device pixels. */
function rowEdge(row: number, height: number, dpr: number): number {
  return Math.round(row * height * dpr);
}

/**
 * How far a view `shift` rows between lines is drawn up, in whole device pixels: a
 * fractional source offset would resample every glyph.
 */
function rowLift(shift: number, height: number, dpr: number): number {
  return Math.round(shift * (height * dpr));
}

/**
 * CSS-pixel top of shown row `row` on the canvas, where `paint` draws it for a view
 * `shift` rows between lines. Hit testing and overlays use this geometry, not the
 * unrounded lift.
 */
export function shownRowTop(row: number, shift: number, height: number, dpr: number): number {
  return (rowEdge(row, height, dpr) - rowLift(shift, height, dpr)) / dpr;
}

/** The shown row `paint` draws at CSS-pixel `y` below the canvas top; not clamped. */
export function shownRowAt(y: number, shift: number, height: number, dpr: number): number {
  const device = y * dpr + rowLift(shift, height, dpr);
  const row = Math.floor(device / (height * dpr));
  // Rounded edges sit within half a device pixel of the exact ones.
  if (rowEdge(row + 1, height, dpr) <= device) return row + 1;
  if (rowEdge(row, height, dpr) > device) return row - 1;
  return row;
}

export class TerminalRenderer {
  readonly #canvas: HTMLCanvasElement;
  readonly #screen: CanvasRenderingContext2D;
  readonly #layer: Layer;
  /** Paints rows into the layer. */
  readonly #ctx: LayerContext;
  #theme: Theme;
  #font: FontSpec;
  #cell: FontCell;
  /** `#cell` fitted to `#metricsDpr`; `#scale` refits it when the ratio changes. */
  #metrics!: CellMetrics;
  #metricsDpr = 0;
  /** Device pixels per row: every row, at every scale, so rows move as whole slots. */
  #pitch = 1;
  /** The device pixel ratio the surfaces are sized for. */
  #dpr = 1;
  /** The layer slot holding screen row 0; screen row `r` is in slot `(origin + r) % slots`. */
  #origin = 0;
  /** Text painted in each layer row; undefined where nothing current is painted. */
  #painted: readonly (string | undefined)[] = [];
  #paintedCursor: { x: number; y: number; shape: number } | null = null;
  #paintedSelection: ReadonlyMap<number, RowRange> = new Map();
  readonly #advances = new Map<string, number>();
  #paintedFrame: Frame | null = null;
  /** Device-pixel offset of the last composite, or -1 to composite again. */
  #composedLift = -1;
  #full = true;
  readonly #parsed = new Map<string, Run[]>();
  /** Per font string: whether printable ASCII advances exactly one cell (`#asciiFits`). */
  readonly #asciiGrid = new Map<string, boolean>();

  constructor(
    canvas: HTMLCanvasElement,
    theme: Theme,
    font: FontSpec,
    private readonly makeLayer: () => Layer = createLayer,
  ) {
    this.#canvas = canvas;
    const layer = makeLayer();
    const screen = canvas.getContext("2d", { alpha: false });
    const ctx = layer.getContext("2d", { alpha: false }) as LayerContext | null;
    if (!screen || !ctx) throw new Error("2D canvas unavailable");
    this.#screen = screen;
    this.#layer = layer;
    this.#ctx = ctx;
    this.#theme = theme;
    this.#font = font;
    this.#cell = this.#measure();
    this.#scale();
  }

  get metrics(): CellMetrics {
    this.#scale();
    return this.#metrics;
  }

  /** Device pixels per CSS pixel at the last paint; row geometry is snapped to them. */
  get dpr(): number {
    return this.#dpr;
  }

  setTheme(theme: Theme): void {
    if (this.#theme === theme) return;
    this.#theme = theme;
    this.#parsed.clear();
    this.#full = true;
  }

  setFont(font: FontSpec): void {
    this.#font = font;
    this.#cell = this.#measure();
    this.#metricsDpr = 0;
    this.#scale();
    this.#advances.clear();
    this.#asciiGrid.clear();
    this.#full = true;
  }

  /** Grid that fits a CSS-pixel box. */
  fit(width: number, height: number): { cols: number; rows: number } {
    this.#scale();
    return {
      cols: Math.max(1, Math.floor(width / this.#metrics.width)),
      rows: Math.max(1, Math.floor(height / this.#metrics.height)),
    };
  }

  /** Size the backing store to the frame's grid at the current device pixel ratio. */
  #ensureSize(cols: number, rows: number): void {
    this.#scale();
    const dpr = this.#metricsDpr;
    const width = Math.ceil(cols * this.#metrics.width * dpr);
    const height = rows * this.#pitch;
    const ring = (rows + 1) * this.#pitch;
    if (
      this.#canvas.width !== width ||
      this.#canvas.height !== height ||
      this.#layer.height !== ring ||
      this.#dpr !== dpr
    ) {
      this.#canvas.width = width;
      this.#canvas.height = height;
      this.#layer.width = width;
      this.#layer.height = ring;
      this.#canvas.style.width = `${width / dpr}px`;
      this.#canvas.style.height = `${height / dpr}px`;
      this.#dpr = dpr;
      this.#origin = 0;
      this.#full = true;
    }
  }

  /**
   * Fit the cell to the current device pixel ratio: the row height rounds to whole
   * device pixels, and the CSS height follows from it, so hit testing and `fit` agree
   * with where rows are painted.
   */
  #scale(): void {
    const dpr = globalThis.devicePixelRatio || 1;
    if (dpr === this.#metricsDpr) return;
    const { width, height, ascent, descent } = this.#cell;
    this.#pitch = Math.max(1, Math.round(height * dpr));
    const rowHeight = this.#pitch / dpr;
    const baseline = Math.round((rowHeight - (ascent + descent)) / 2 + ascent);
    this.#metrics = { width, height: rowHeight, baseline };
    this.#metricsDpr = dpr;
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
    // No kerning, and ligatures only when asked: a run drawn in one call keeps one
    // glyph per cell, or one ligature per as many cells as characters it joins.
    // Resizing the canvas resets this state, so set it on every paint.
    if ("textRendering" in ctx) ctx.textRendering = this.#font.ligatures ? "optimizeLegibility" : "optimizeSpeed";
    if ("fontKerning" in ctx) ctx.fontKerning = "none";

    const previous = this.#paintedFrame;
    const full = this.#full || !previous || previous.cols !== frame.cols || previous.rows !== frame.rows;
    const cursor =
      showCursor && frame.off === 0 && frame.cx < frame.cols && frame.cy < frame.rows
        ? { x: frame.cx, y: frame.cy, shape: frame.cursorShape }
        : null;
    // The same rows republished under a new `off` (a history view pinned while live
    // output scrolls) are already where they belong.
    const sameRows = !!previous && previous.lines === frame.lines && previous.below === frame.below;
    let moved = false;
    if (previous && !full && !sameRows) {
      if (previous.off !== frame.off) {
        this.#moveRows(frame.off - previous.off, frame.rows + 1);
        moved = true;
      } else {
        const scrolled = liveShift(previous, frame);
        if (scrolled > 0 && scrolled < frame.rows) {
          this.#moveRows(-scrolled, frame.rows + 1);
          moved = true;
        }
      }
    }
    const oldCursor = this.#paintedCursor;
    // The layer's last row is the one below a view between lines.
    const lines = Array.from({ length: frame.rows + 1 }, (_, row) => shownLine(frame, row) ?? "");
    const dirty = new Set<number>();
    const ranges = new Map<number, RowRange>();
    for (let row = 0; row < lines.length; row++) {
      const range = selectionColor ? selected?.(row - frame.off) : undefined;
      if (range) ranges.set(row, range);
      const old = this.#paintedSelection.get(row);
      if (full || this.#painted[row] !== lines[row] || old?.start !== range?.start || old?.end !== range?.end) {
        dirty.add(row);
      }
    }
    // A full paint already redraws every row, and after a resize the old cursor's row
    // may lie beyond the new grid, where the ring would wrap it onto a live slot.
    if (!full && (oldCursor?.x !== cursor?.x || oldCursor?.y !== cursor?.y || oldCursor?.shape !== cursor?.shape)) {
      if (oldCursor) dirty.add(oldCursor.y);
      if (cursor) dirty.add(cursor.y);
    }

    const slot = (row: number) => (this.#origin + row) % lines.length;
    for (const row of dirty) this.#paintRow(slot(row), lines[row]!, frame.cols, ranges.get(row), selectionColor);
    if (cursor && dirty.has(cursor.y)) this.#paintCursor(frame, cursor.x, cursor.y, slot(cursor.y));

    // Whole device pixels: a fractional source offset would resample every glyph.
    const lift = rowLift(frame.shift ?? 0, this.#metrics.height, this.#dpr);
    this.#screen.setTransform(1, 0, 0, 1, 0, 0);
    if (full || moved || lift !== this.#composedLift) {
      this.#composite(lift, 0, lines.length);
      this.#composedLift = lift;
    } else {
      // The screen still shows everything else: copy only the bands painted now.
      const rows = [...dirty].sort((a, b) => a - b);
      for (let first = 0; first < rows.length; ) {
        let last = first;
        while (last + 1 < rows.length && rows[last + 1] === rows[last]! + 1) last++;
        this.#composite(lift, rows[first]!, rows[last]! + 1);
        first = last + 1;
      }
    }

    this.#painted = lines;
    this.#paintedCursor = cursor;
    this.#paintedSelection = ranges;
    this.#paintedFrame = frame;
    this.#full = false;
  }

  /**
   * Move painted rows down by `by` (up when negative) by rotating the ring: each row
   * keeps its slot and pixels. Rows that came in from beyond either end hold whatever
   * the slot last showed, so they stay unpainted and are drawn fresh.
   */
  #moveRows(by: number, total: number): void {
    const painted: (string | undefined)[] = new Array(total).fill(undefined);
    const selection = new Map<number, RowRange>();
    for (let row = 0; row < total; row++) {
      const from = row - by;
      if (from < 0 || from >= total) continue;
      painted[row] = this.#painted[from];
      const range = this.#paintedSelection.get(from);
      if (range) selection.set(row, range);
    }
    this.#origin = (((this.#origin - by) % total) + total) % total;
    // The cursor moved with its row; paint that row again without it.
    const cursor = this.#paintedCursor;
    if (cursor && cursor.y + by >= 0 && cursor.y + by < total) painted[cursor.y + by] = undefined;
    this.#painted = painted;
    this.#paintedSelection = selection;
    this.#paintedCursor = null;
  }

  /**
   * Free the backing stores and caches while nothing is shown (a hidden pane, or no
   * frame yet). The next paint sizes the surfaces again and repaints in full.
   */
  release(): void {
    this.#canvas.width = 0;
    this.#canvas.height = 0;
    this.#layer.width = 0;
    this.#layer.height = 0;
    this.#parsed.clear();
    this.#advances.clear();
    this.#painted = [];
    this.#paintedCursor = null;
    this.#paintedSelection = new Map();
    this.#paintedFrame = null;
    this.#origin = 0;
    this.#full = true;
    this.#composedLift = -1;
  }

  /**
   * Copy screen rows `[from, to)` from the layer to the screen, `lift` device pixels
   * up and clipped to it. A band that wraps past the ring's last slot takes two copies.
   */
  #composite(lift: number, from: number, to: number): void {
    const { width, height } = this.#canvas;
    const ring = this.#layer.height;
    const pitch = this.#pitch;
    let top = Math.max(from * pitch, lift);
    const bottom = Math.min(to * pitch, lift + height);
    while (top < bottom) {
      const source = (this.#origin * pitch + top) % ring;
      const span = Math.min(bottom - top, ring - source);
      this.#screen.drawImage(this.#layer, 0, source, width, span, 0, top - lift, width, span);
      top += span;
    }
  }

  invalidate(): void {
    this.#full = true;
    this.#composedLift = -1;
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
   * selected text stays readable: the selection tints rather than covers.
   */
  /**
   * Place the context at the top of a layer slot. The offset is whole device pixels,
   * so a row paints the same pixels in any slot and rows meet without seams.
   */
  #enterSlot(slot: number): void {
    this.#ctx.setTransform(this.#dpr, 0, 0, this.#dpr, 0, slot * this.#pitch);
  }

  #paintRow(slot: number, line: string, cols: number, range?: RowRange, selectionColor = ""): void {
    const ctx = this.#ctx;
    const { width: cw, height: ch } = this.#metrics;
    const left = (col: number) => this.#snap(col * cw);
    ctx.save();
    this.#enterSlot(slot);
    ctx.fillStyle = css(this.#theme.bg);
    ctx.fillRect(0, 0, left(cols), ch);
    const runs = this.#runs(line);
    for (const run of runs) {
      if (!run.bg) continue;
      ctx.fillStyle = css(run.bg);
      ctx.fillRect(left(run.col), 0, left(run.col + run.cells) - left(run.col), ch);
    }
    if (range && selectionColor) {
      ctx.fillStyle = selectionColor;
      ctx.fillRect(left(range.start), 0, left(range.end) - left(range.start), ch);
    }
    // Glyphs that overhang the cell stay in their slot: a neighbouring slot may hold
    // the other end of the ring.
    ctx.beginPath();
    ctx.rect(0, 0, left(cols), ch);
    ctx.clip();
    for (const run of runs) this.#paintRunText(run, run.fg);
    ctx.restore();
  }

  /**
   * Whether printable ASCII in the current font advances exactly one cell per
   * character: then a run in one `fillText` lands on the grid. With ligatures off
   * the font must also join nothing, or the browser must be able to stop it.
   */
  #asciiFits(font: string, cw: number): boolean {
    const ctx = this.#ctx;
    let fits = this.#asciiGrid.get(font);
    if (fits === undefined) {
      const sample = "The quick brown fox -> jumps over 0123456789 !=<>[]{}|~_";
      fits =
        Math.abs(ctx.measureText(sample).width - sample.length * cw) < 0.25 &&
        (!!this.#font.ligatures || "textRendering" in ctx || this.#drawsGlyphByGlyph(font, cw));
      this.#asciiGrid.set(font, fits);
    }
    return fits;
  }

  /**
   * Without `textRendering` (WebKit) ligatures cannot be turned off, so compare:
   * pairs that fonts join, drawn as one run and glyph by glyph on the grid, must
   * leave the same pixels.
   */
  #drawsGlyphByGlyph(font: string, cw: number): boolean {
    const probe = "-> => != == <= >= === www fi ff fl :: // <- |> && || ++ .. 0x ~@ #{";
    const size = Math.ceil(this.#font.size * 2);
    const draw = (whole: boolean) => {
      const layer = this.makeLayer();
      layer.width = Math.ceil(probe.length * cw);
      layer.height = size;
      const ctx = layer.getContext("2d") as LayerContext | null;
      if (!ctx?.getImageData) return null;
      ctx.font = font;
      if ("fontKerning" in ctx) ctx.fontKerning = "none";
      ctx.textBaseline = "alphabetic";
      ctx.fillStyle = "#fff";
      if (whole) ctx.fillText(probe, 0, size * 0.75);
      else for (const [col, glyph] of [...probe].entries()) ctx.fillText(glyph, col * cw, size * 0.75);
      return ctx.getImageData(0, 0, layer.width, layer.height).data;
    };
    const whole = draw(true);
    const glyphs = draw(false);
    // Antialiasing may round a few edge pixels apart; a joined glyph changes whole strokes.
    return (
      !!whole &&
      !!glyphs &&
      whole.length === glyphs.length &&
      whole.every((byte, i) => Math.abs(byte - glyphs[i]!) <= 64)
    );
  }

  #paintRunText(run: Run, color: Theme["fg"]): void {
    const ctx = this.#ctx;
    const { width: cw, baseline } = this.#metrics;
    ctx.fillStyle = css(color);
    // Reading `ctx.font` back serializes it; key caches by the string set here.
    const font = this.#fontString(run.bold);
    ctx.font = font;
    if (
      isNarrowRun(run) &&
      run.text.length === run.cells &&
      PRINTABLE_ASCII.test(run.text) &&
      this.#asciiFits(font, cw)
    ) {
      // One call per run: placing each glyph separately dominated scroll frames.
      ctx.fillText(run.text, run.col * cw, baseline);
      return;
    }
    if (isNarrowRun(run)) {
      // Glyphs that advance exactly one cell share one call, like an ASCII run;
      // the rest are placed and fitted one by one.
      let col = run.col;
      let batch = "";
      let batchCol = col;
      const flush = () => {
        if (batch.trim()) ctx.fillText(batch, batchCol * cw, baseline);
        batch = "";
      };
      for (let i = 0; i < run.text.length; ) {
        const units = scalarUnits(run.text, i);
        const glyph = run.text.slice(i, i + units);
        if (this.#fillsOneCell(glyph, font, cw)) {
          if (!batch) batchCol = col;
          batch += glyph;
        } else {
          flush();
          this.#fillGlyph(glyph, font, col * cw, baseline, cw);
        }
        col++;
        i += units;
      }
      flush();
      return;
    }
    // One wide glyph or cluster spanning `cells`.
    this.#fillGlyph(run.text.normalize("NFC"), font, run.col * cw, baseline, run.cells * cw);
  }

  /**
   * Whether `glyph` can join a one-call batch: its advance is the cell width, it is
   * not drawn with the emoji faces, and ASCII only where the font joins no glyphs.
   */
  #fillsOneCell(glyph: string, font: string, cw: number): boolean {
    if (glyph.length === 1 && glyph < "\x7f") return glyph === " " || this.#asciiFits(font, cw);
    return !(this.#font.emoji && wantsEmoji(glyph)) && Math.abs(this.#advance(glyph, font) - cw) < 0.01;
  }

  /** The glyph's advance in `font`, the string last set on the context. */
  #advance(glyph: string, font: string): number {
    const key = font + "\0" + glyph;
    let advance = this.#advances.get(key);
    if (advance === undefined) {
      advance = this.#ctx.measureText(glyph).width;
      if (this.#advances.size >= PARSE_CACHE_LIMIT) this.#advances.delete(this.#advances.keys().next().value!);
      this.#advances.set(key, advance);
    }
    return advance;
  }

  /**
   * Draw within `room` pixels, shrinking uniformly when the font's advance is wider.
   * Emoji draw with the color faces first: fallback text fonts carry monochrome
   * glyphs for some emoji bases, which would also split a joined sequence.
   * `font` is the string set on the context: reading `ctx.font` back serializes it.
   */
  #fillGlyph(glyph: string, font: string, x: number, y: number, room: number): void {
    const ctx = this.#ctx;
    if (this.#font.emoji && wantsEmoji(glyph)) {
      const emoji = `${this.#font.size}px ${this.#font.emoji}`;
      ctx.font = emoji;
      this.#fitGlyph(glyph, emoji, x, y, room);
      ctx.font = font;
      return;
    }
    this.#fitGlyph(glyph, font, x, y, room);
  }

  #fitGlyph(glyph: string, font: string, x: number, y: number, room: number): void {
    const ctx = this.#ctx;
    const advance = this.#advance(glyph, font);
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

  #paintCursor(frame: Frame, cx: number, cy: number, slot: number): void {
    const ctx = this.#ctx;
    const { width: cw, height: ch, baseline } = this.#metrics;
    const runs = this.#runs(frame.lines[cy] ?? "");
    const under = runs.find((run) => cx >= run.col && cx < run.col + run.cells);
    const wide = under && !isNarrowRun(under);
    const col = wide ? under.col : cx;
    const cells = wide ? under.cells : 1;
    // The slot's own device-pixel edges (the pitch is whole device pixels): an edge
    // past them antialiases into the neighbouring row, which a blink does not repaint,
    // and leaves a hairline there.
    const left = this.#snap(col * cw);
    const right = this.#snap((col + cells) * cw);
    const line = Math.max(1 / this.#dpr, this.#snap(2));
    ctx.save();
    this.#enterSlot(slot);
    ctx.beginPath();
    ctx.rect(left, 0, right - left, ch);
    ctx.clip();
    ctx.fillStyle = css(this.#theme.cursor);
    switch (frame.cursorShape) {
      case 1: // underline
        ctx.fillRect(left, ch - line, right - left, line);
        break;
      case 2: // beam
        ctx.fillRect(left, 0, line, ch);
        break;
      default: {
        // A block cursor is a reversed cell: put the glyph back over it.
        ctx.fillRect(left, 0, right - left, ch);
        if (!under) break;
        const glyph = wide ? under.text : glyphAt(under, cx);
        if (!glyph || glyph === " ") break;
        ctx.fillStyle = css(this.#theme.cursorText);
        const font = this.#fontString(under.bold);
        ctx.font = font;
        this.#fillGlyph(glyph, font, col * cw, baseline, cells * cw);
      }
    }
    ctx.restore();
  }

  #fontString(bold: boolean): string {
    return `${bold ? "bold " : ""}${this.#font.size}px ${this.#font.family}`;
  }

  #measure(): FontCell {
    const ctx = this.#ctx;
    ctx.font = this.#fontString(false);
    const sample = ctx.measureText("M");
    const width = Math.max(1, sample.width);
    const ascent = sample.fontBoundingBoxAscent || this.#font.size * 0.8;
    const descent = sample.fontBoundingBoxDescent || this.#font.size * 0.2;
    const height = Math.ceil((ascent + descent) * (this.#font.lineHeight ?? 1.1));
    return { width, height, ascent, descent };
  }
}

function glyphAt(run: Run, col: number): string {
  let at = 0;
  for (let n = run.col; n < col && at < run.text.length; n++) at += scalarUnits(run.text, at);
  return run.text.slice(at, at + scalarUnits(run.text, at));
}
