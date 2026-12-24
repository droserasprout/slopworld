//! Hit testing for OSC 8 links, URLs, file paths and card keys printed in terminal rows.
//!
//! URLs open on the host; file paths go to the terminal's path menu, which checks
//! them against the daemon first. A card key is only a shape here: the pane knows the boards.

import { invoke } from "@tauri-apps/api/core";
import type { ClipboardHost } from "../platform/clipboard";
import { type Frame, shownLine, shownRowCount } from "./frames";
import { pathAt } from "./pathScan";
import { type Cell, rowGlyphs } from "./selection";

export interface TerminalPathRequest {
  readonly session: string;
  readonly path: string;
  readonly line?: number;
}

/** Columns `[start, end)` of one row covered by a link. */
export interface LinkSpan {
  readonly row: number;
  readonly start: number;
  readonly end: number;
}

export type TerminalLink =
  { readonly href: string; readonly spans?: readonly LinkSpan[] } | { readonly file: TerminalPathRequest };

const URL = /(?<![a-z])https?:\/\/[^\s<>"'`]+/giu;

function urlLink(href: string): string | undefined {
  try {
    const parsed = new globalThis.URL(href);
    if (["https:", "http:"].includes(parsed.protocol) && parsed.hostname) return parsed.href;
  } catch {
    // Malformed terminal text is ordinary text.
  }
}

function trimUrl(text: string): string {
  let result = text;
  let before: string;
  // A stripped bracket can uncover more punctuation: "(see https://a.example/b.)".
  do {
    before = result;
    result = trimUrlEnd(result);
  } while (result !== before);
  return result;
}

function trimUrlEnd(text: string): string {
  let result = text.replace(/[.,;:!?]+$/u, "");
  for (const [open, close] of [
    ["(", ")"],
    ["[", "]"],
    ["{", "}"],
  ] as const) {
    const count = (ch: string) => result.split(ch).length;
    while (result.endsWith(close) && count(close) > count(open)) result = result.slice(0, -1);
  }
  return result;
}

interface Scanned {
  readonly text: string;
  /** For each UTF-16 unit of `text`: its row and the glyph's columns. */
  readonly cells: readonly LinkSpan[];
  readonly hit: number;
  readonly explicit: string | null | undefined;
}

function scanRow(frame: Frame, row: number, hitCol = -1): Scanned {
  const glyphs = rowGlyphs(shownLine(frame, row) ?? "", frame.cols);
  let text = "";
  let hit = -1;
  const cells: LinkSpan[] = [];
  for (let col = 0; col < glyphs.length; ) {
    const glyph = glyphs[col];
    const end = glyph?.end ?? col + 1;
    if (hitCol >= col && hitCol < end) hit = text.length;
    const piece = glyph?.text ?? " ";
    for (let i = 0; i < piece.length; i++) cells.push({ row, start: col, end });
    text += piece;
    col = end;
  }
  return { text, cells, hit, explicit: glyphs[hitCol]?.url };
}

/** Merge per-unit cells into one span per row. */
function spansOf(cells: readonly LinkSpan[]): LinkSpan[] {
  const spans: LinkSpan[] = [];
  for (const cell of cells) {
    const last = spans.at(-1);
    if (last && last.row === cell.row) spans[spans.length - 1] = { ...last, end: Math.max(last.end, cell.end) };
    else spans.push(cell);
  }
  return spans;
}

/** An OSC 8 link covers the cells carrying its target, wherever SGR splits them. */
function explicitSpans(frame: Frame, cell: Cell, href: string): LinkSpan[] {
  const glyphs = rowGlyphs(shownLine(frame, cell.row) ?? "", frame.cols);
  let start = glyphs[cell.col]?.col ?? cell.col;
  let end = glyphs[cell.col]?.end ?? cell.col + 1;
  while (start > 0 && glyphs[start - 1]?.url === href) start = glyphs[start - 1]!.col;
  while (end < frame.cols && glyphs[end]?.url === href) end = glyphs[end]!.end;
  return [{ row: cell.row, start, end }];
}

/** The URL under a cell: OSC 8 first, then plain text joined across wrapped rows. */
export function urlAt(frame: Frame, cell: Cell): { href: string; spans: LinkSpan[] } | undefined {
  const target = scanRow(frame, cell.row, cell.col);
  if (target.explicit) {
    const href = urlLink(target.explicit);
    return href ? { href, spans: explicitSpans(frame, cell, target.explicit) } : undefined;
  }
  if (target.hit < 0) return;

  let { text, hit } = target;
  let cells = [...target.cells];
  // The wire carries physical rows. A full-width row followed by text in
  // column zero can continue a URL, including one split inside its scheme.
  for (let row = cell.row - 1; row >= 0 && /^\S/u.test(text); row--) {
    const previous = scanRow(frame, row);
    if (!/\S$/u.test(previous.text)) break;
    text = previous.text + text;
    cells = [...previous.cells, ...cells];
    hit += previous.text.length;
  }
  const count = shownRowCount(frame);
  for (let row = cell.row + 1; row < count && /\S$/u.test(text); row++) {
    const next = scanRow(frame, row);
    if (!/^\S/u.test(next.text)) break;
    text += next.text;
    cells = [...cells, ...next.cells];
  }
  for (const match of text.matchAll(URL)) {
    const trimmed = trimUrl(match[0]);
    if (hit < match.index || hit >= match.index + match[0].length) continue;
    if (hit >= match.index + trimmed.length) return;
    const href = urlLink(trimmed);
    return href ? { href, spans: spansOf(cells.slice(match.index, match.index + trimmed.length)) } : undefined;
  }
}

/** A file path under a cell, scanned in the row's text. */
export function pathLinkAt(frame: Frame, cell: Cell): TerminalPathRequest | undefined {
  const row = scanRow(frame, cell.row, cell.col);
  if (row.hit < 0) return;
  const hit = pathAt(row.text, row.hit);
  return hit && { session: frame.name, path: hit.path, line: hit.line > 0 ? hit.line : undefined };
}

/** A card key's shape, `PREFIX-NUMBER`, in a whole word of the characters a prefix may hold. */
const CARD_WORD = /[A-Za-z0-9_-]+/gu;
const CARD_KEY = /^[A-Za-z0-9_-]+-\d+$/u;

/** The word under a cell when it has a card key's shape (`UTF-8` does too). */
export function cardKeyAt(frame: Frame, cell: Cell): { key: string; spans: LinkSpan[] } | undefined {
  const row = scanRow(frame, cell.row, cell.col);
  if (row.hit < 0) return;
  for (const { 0: key, index } of row.text.matchAll(CARD_WORD)) {
    const end = index + key.length;
    if (row.hit < index || row.hit >= end) continue;
    return CARD_KEY.test(key) ? { key, spans: spansOf(row.cells.slice(index, end)) } : undefined;
  }
}

/** Ctrl+click target: a URL wins over a path. */
export function linkAt(frame: Frame, cell: Cell): TerminalLink | undefined {
  const url = urlAt(frame, cell);
  if (url) return url;
  const file = pathLinkAt(frame, cell);
  return file && { file };
}

export async function openUrl(host: ClipboardHost, href: string): Promise<void> {
  if (host === "tauri") await invoke("terminal_open_url", { href });
  else window.open(href, "_blank", "noopener,noreferrer");
}
