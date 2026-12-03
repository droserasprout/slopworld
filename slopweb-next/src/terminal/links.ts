//! Hit testing for OSC 8 links and paths printed in terminal rows.
//! File consumers register a typed handler and resolve paths in session scope.

import { invoke } from "@tauri-apps/api/core";
import type { ClipboardHost } from "../platform/clipboard";
import type { Frame } from "./frames";
import { rowGlyphs, type Cell } from "./selection";

export interface TerminalPathRequest {
  readonly session: string;
  readonly path: string;
  readonly line?: number;
}

export type TerminalLink = { readonly href: string } | { readonly file: TerminalPathRequest };

type PathHandler = (request: TerminalPathRequest) => void | Promise<void>;
const pathHandlers = new Set<PathHandler>();

export const terminalLinkHandlers = {
  register(handler: PathHandler): () => void {
    pathHandlers.add(handler);
    return () => pathHandlers.delete(handler);
  },
};

const URL = /(?<![a-z])https?:\/\/[^\s<>"'`]+/giu;
const PATH = /(?:\.{1,2}\/|~\/|\/)?[\p{L}\p{N}_@.+=-]+(?:\/[\p{L}\p{N}_@.+=-]+)+(?::\d+)?|(?:\/[\p{L}\p{N}_@.+=-]+|[\p{L}\p{N}_@.+=-]+):\d+/gu;

function urlLink(href: string): TerminalLink | undefined {
  try {
    const parsed = new globalThis.URL(href);
    if (["https:", "http:"].includes(parsed.protocol) && parsed.hostname) return { href: parsed.href };
  } catch {
    // Malformed terminal text is ordinary text.
  }
}

function trimUrl(text: string): string {
  let result = text.replace(/[.,;:!?]+$/u, "");
  for (const [open, close] of [["(", ")"], ["[", "]"], ["{", "}"]] as const) {
    const count = (ch: string) => result.split(ch).length;
    while (result.endsWith(close) && count(close) > count(open)) result = result.slice(0, -1);
  }
  return result;
}

function scanRow(frame: Frame, row: number, hitCol = -1) {
  const cells = rowGlyphs(frame.lines[row] ?? "", frame.cols);
  let text = "";
  let hit = -1;
  for (let col = 0; col < cells.length;) {
    const glyph = cells[col];
    const end = glyph?.end ?? col + 1;
    if (hitCol >= col && hitCol < end) hit = text.length;
    text += glyph?.text ?? " ";
    col = end;
  }
  return { text, hit, explicit: cells[hitCol]?.url };
}

export function linkAt(frame: Frame, cell: Cell): TerminalLink | undefined {
  const targetRow = scanRow(frame, cell.row, cell.col);
  if (targetRow.explicit) return urlLink(targetRow.explicit);
  if (targetRow.hit < 0) return;

  let { text, hit } = targetRow;
  // The wire carries physical rows. A full-width row followed by text in
  // column zero can continue a URL, including one split inside its scheme.
  for (let row = cell.row - 1; row >= 0 && /^\S/u.test(text); row--) {
    const previous = scanRow(frame, row).text;
    if (!/\S$/u.test(previous)) break;
    text = previous + text;
    hit += previous.length;
  }
  for (let row = cell.row + 1; row < frame.rows && /\S$/u.test(text); row++) {
    const next = scanRow(frame, row).text;
    if (!/^\S/u.test(next)) break;
    text += next;
  }
  for (const match of text.matchAll(URL)) {
    const href = trimUrl(match[0]);
    if (hit >= match.index && hit < match.index + match[0].length) {
      return hit < match.index + href.length ? urlLink(href) : undefined;
    }
  }

  for (const match of targetRow.text.matchAll(PATH)) {
    if (targetRow.hit < match.index || targetRow.hit >= match.index + match[0].length) continue;
    const target = /^(.*?)(?::(\d+))?$/u.exec(match[0]);
    if (!target?.[1]) continue;
    const line = Number(target[2]);
    return {
      file: {
        session: frame.name,
        path: target[1],
        line: Number.isSafeInteger(line) && line > 0 ? line : undefined,
      },
    };
  }
}

export async function openTerminalLink(host: ClipboardHost, link: TerminalLink): Promise<void> {
  if ("file" in link) {
    for (const handle of [...pathHandlers]) await handle(link.file);
  } else if (host === "tauri") {
    await invoke("terminal_open_url", { href: link.href });
  } else {
    window.open(link.href, "_blank", "noopener,noreferrer");
  }
}
