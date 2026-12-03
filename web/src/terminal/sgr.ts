//! Daemon row parser.
//!
//! The daemon's emulator already resolved the screen, so a row only carries SGR colour
//! escapes, CHA column markers, private `CSI <scalars>;<cells> z` cluster markers and
//! OSC 8 links. Daemon columns own glyph widths: never re-derive them from Unicode
//! tables or font metrics. Ported from the RimWorld client's `Sgr.cs`.

import type { Theme, Rgb } from "./theme";

export interface Run {
  readonly text: string;
  /** First cell the run occupies. */
  readonly col: number;
  /** Cells occupied. Equal to the scalar count unless the run is one wide glyph or cluster. */
  readonly cells: number;
  readonly fg: Rgb;
  readonly bg: Rgb | null;
  readonly bold: boolean;
  readonly url: string | null;
  /** One indivisible multi-scalar cell from a `z` marker. */
  readonly cluster: boolean;
}

interface Attr {
  fg: Rgb;
  bg: Rgb | null;
  bold: boolean;
  faint: boolean;
  reverse: boolean;
}

const FAINT_MIX = 0.55;
const MAX_CLUSTER_CELLS = 32;

export function scalarUnits(text: string, at: number): number {
  const code = text.charCodeAt(at);
  if (code >= 0xd800 && code <= 0xdbff && at + 1 < text.length) {
    const next = text.charCodeAt(at + 1);
    if (next >= 0xdc00 && next <= 0xdfff) return 2;
  }
  return 1;
}

export function scalarCount(text: string): number {
  let count = 0;
  for (let i = 0; i < text.length; i += scalarUnits(text, i)) count++;
  return count;
}

/** UTF-16 offset of scalar `index`. */
function scalarOffset(text: string, index: number): number {
  let at = 0;
  for (let n = 0; n < index && at < text.length; n++) at += scalarUnits(text, at);
  return at;
}

/** Whether every scalar in the run takes exactly one cell. */
export function isNarrowRun(run: Run): boolean {
  return !run.cluster && run.cells === scalarCount(run.text);
}

export function parseLine(line: string, theme: Theme): Run[] {
  const runs: Run[] = [];
  if (!line) return runs;

  const fresh = (): Attr => ({ fg: theme.fg, bg: null, bold: false, faint: false, reverse: false });
  let attr = fresh();
  // A link is not an SGR attribute: the reset that opens each daemon run must not drop it.
  let url: string | null = null;
  let text = "";
  let penCol = 0;
  let runStart = 0;

  const flush = (col: number, merge = true): void => {
    if (!text) return;
    let fg = attr.reverse ? (attr.bg ?? theme.bg) : attr.fg;
    const bg = attr.reverse ? attr.fg : attr.bg;
    if (attr.bold && !attr.reverse) fg = brighten(fg);
    // Towards the background, not towards black, so faint text recedes on light schemes too.
    if (attr.faint && !attr.reverse) fg = mix(bg ?? theme.bg, fg, FAINT_MIX);
    const link = url || null;

    // Runs split on every escape; merge those that draw identically and touch.
    const prev = runs[runs.length - 1];
    if (
      merge &&
      prev &&
      !prev.cluster &&
      prev.col + prev.cells === col &&
      isNarrowRun(prev) &&
      sameRgb(prev.fg, fg) &&
      sameOptionalRgb(prev.bg, bg) &&
      prev.bold === attr.bold &&
      prev.url === link
    ) {
      const merged = prev.text + text;
      runs[runs.length - 1] = { ...prev, text: merged, cells: scalarCount(merged) };
    } else {
      runs.push({ text, col, cells: scalarCount(text), fg, bg, bold: attr.bold, url: link, cluster: false });
    }
    text = "";
  };

  let i = 0;
  while (i < line.length) {
    const ch = line.charCodeAt(i);
    if (ch === 0x1b && line[i + 1] === "[") {
      let j = i + 2;
      while (j < line.length && !(line.charCodeAt(j) >= 0x40 && line.charCodeAt(j) <= 0x7e)) j++;
      const final = line[j];
      if (final === "m") {
        flush(runStart);
        attr = applySgr(line.slice(i + 2, j), attr, fresh, theme);
      } else if (final === "G") {
        flush(runStart);
        const n = parseParam(line.slice(i + 2, j));
        const next = n > 0 ? n - 1 : 0;
        // A one-column skip after a glyph means that glyph was two cells wide.
        if (next === penCol + 1) widenLast(runs, penCol);
        penCol = next;
        runStart = penCol;
      } else if (final === "z") {
        const cluster = readCluster(line, i + 2, j);
        if (cluster) {
          flush(runStart);
          text = cluster.text;
          flush(penCol, false);
          const last = runs[runs.length - 1]!;
          runs[runs.length - 1] = { ...last, cells: cluster.cells, cluster: true };
          penCol += cluster.cells;
          runStart = penCol;
          i = cluster.next;
          continue;
        }
      }
      i = j + 1;
      continue;
    }

    if (ch === 0x1b && line[i + 1] === "]") {
      let j = i + 2;
      while (j < line.length && line[j] !== "\x07" && !(line[j] === "\x1b" && line[j + 1] === "\\")) j++;
      flush(runStart);
      url = osc8(line.slice(i + 2, j)) ?? url;
      i = line[j] === "\x1b" ? j + 2 : j + 1;
      continue;
    }

    if (!text) runStart = penCol;
    const units = scalarUnits(line, i);
    text += line.slice(i, i + units);
    penCol++;
    i += units;
  }
  flush(runStart);
  return runs;
}

function widenLast(runs: Run[], penCol: number): void {
  const last = runs[runs.length - 1];
  if (!last || last.col + last.cells !== penCol) return;
  const count = scalarCount(last.text);
  if (count > 1 && !last.cluster) {
    const tailAt = scalarOffset(last.text, count - 1);
    runs[runs.length - 1] = { ...last, text: last.text.slice(0, tailAt), cells: count - 1 };
    runs.push({ ...last, text: last.text.slice(tailAt), col: penCol - 1, cells: 2 });
  } else {
    runs[runs.length - 1] = { ...last, cells: last.cells + 1 };
  }
}

/** Decode a cluster marker atomically; a malformed one leaves the pen untouched. */
function readCluster(line: string, start: number, end: number): { text: string; cells: number; next: number } | null {
  const params = line.slice(start, end).split(";");
  if (params.length !== 2) return null;
  const scalars = parseParam(params[0]!);
  const cells = parseParam(params[1]!);
  if (scalars < 1 || cells < 1 || cells > MAX_CLUSTER_CELLS || scalars > line.length - end - 1) return null;
  let at = end + 1;
  for (let n = 0; n < scalars; n++) {
    if (at >= line.length || line[at] === "\x1b") return null;
    at += scalarUnits(line, at);
  }
  return { text: line.slice(end + 1, at), cells, next: at };
}

function osc8(body: string): string | null {
  // OSC 8 ; params ; URI — an empty URI ends the link.
  if (!body.startsWith("8;")) return null;
  const uri = body.slice(body.indexOf(";", 2) + 1);
  return uri;
}

function applySgr(params: string, attr: Attr, fresh: () => Attr, theme: Theme): Attr {
  if (!params) return fresh();
  const next = { ...attr };
  const values = params.split(";").map(parseParam);
  for (let k = 0; k < values.length; k++) {
    const n = values[k]!;
    if (n < 0) continue;
    switch (n) {
      case 0:
        Object.assign(next, fresh());
        break;
      case 1:
        next.bold = true;
        break;
      case 2:
        next.faint = true;
        break;
      case 22:
        next.bold = false;
        next.faint = false;
        break;
      case 7:
        next.reverse = true;
        break;
      case 27:
        next.reverse = false;
        break;
      case 39:
        next.fg = theme.fg;
        break;
      case 49:
        next.bg = null;
        break;
      case 38:
      case 48: {
        const mode = values[++k];
        let color: Rgb | null = null;
        if (mode === 5) {
          const index = values[++k] ?? -1;
          if (index >= 0) color = xterm256(index, theme);
        } else if (mode === 2) {
          const r = values[++k] ?? -1;
          const g = values[++k] ?? -1;
          const b = values[++k] ?? -1;
          if (r >= 0 && g >= 0 && b >= 0) color = [r, g, b];
        }
        if (color) {
          if (n === 38) next.fg = color;
          else next.bg = color;
        }
        break;
      }
      default:
        if (n >= 30 && n <= 37) next.fg = theme.ansi[n - 30]!;
        else if (n >= 90 && n <= 97) next.fg = theme.ansi[n - 90 + 8]!;
        else if (n >= 40 && n <= 47) next.bg = theme.ansi[n - 40]!;
        else if (n >= 100 && n <= 107) next.bg = theme.ansi[n - 100 + 8]!;
    }
  }
  return next;
}

function parseParam(value: string): number {
  if (!value || !/^\d+$/.test(value)) return -1;
  return Number(value);
}

export function xterm256(index: number, theme: Theme): Rgb {
  if (index < 16) return theme.ansi[Math.max(0, Math.min(15, index))]!;
  if (index < 232) {
    const n = index - 16;
    const level = (c: number) => (c === 0 ? 0 : 55 + c * 40);
    return [level(Math.floor(n / 36)), level(Math.floor((n % 36) / 6)), level(n % 6)];
  }
  const v = 8 + (index - 232) * 10;
  return [v, v, v];
}

function brighten([r, g, b]: Rgb): Rgb {
  return [Math.min(255, r * 1.25), Math.min(255, g * 1.25), Math.min(255, b * 1.25)];
}

function mix(from: Rgb, to: Rgb, t: number): Rgb {
  return [from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t, from[2] + (to[2] - from[2]) * t];
}

function sameRgb(a: Rgb, b: Rgb): boolean {
  return a[0] === b[0] && a[1] === b[1] && a[2] === b[2];
}

function sameOptionalRgb(a: Rgb | null, b: Rgb | null): boolean {
  return a === b || (a !== null && b !== null && sameRgb(a, b));
}
