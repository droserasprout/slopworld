//! Palette filtering and ordering (mod `PaletteSearch`, `PaletteHistory`) over a
//! caller's snapshot. Indices name the caller's rows; running them stays with the
//! palette.

import { fuzzyMatch } from "./fuzzy";

/** A hidden ID match costs this much against a label match. */
const ID_COST = 80;
export const HISTORY_CAPACITY = 8;

export interface SearchEntry {
  readonly label: string;
  readonly enabled: boolean;
  readonly id?: string;
  readonly group?: string;
}

export interface SearchHit {
  readonly index: number;
  /** Matched label positions; empty for an ID match or no filter. */
  readonly hits: readonly number[];
}

export interface CommandResult {
  readonly hits: SearchHit[];
  /** How many leading hits are recently used ones (only without a filter). */
  readonly recentCount: number;
}

/**
 * Without a filter: enabled recent commands first, then every enabled command in
 * first-seen group order and catalog order within a group. With one: label matches,
 * then penalized ID matches, by score, recency breaking ties, catalog order last.
 */
export function searchCommands(entries: readonly SearchEntry[], filter: string, recent: readonly string[]): CommandResult {
  if (!filter) {
    const listed = new Set<number>();
    const hits: SearchHit[] = [];
    for (const id of recent) {
      const index = entries.findIndex((entry) => entry.id === id);
      if (index >= 0 && entries[index]!.enabled && !listed.has(index)) {
        listed.add(index);
        hits.push({ index, hits: [] });
      }
    }
    const recentCount = hits.length;
    const groups = new Map<string | undefined, number[]>();
    entries.forEach((entry, index) => {
      if (!entry.enabled) return;
      const list = groups.get(entry.group) ?? [];
      list.push(index);
      groups.set(entry.group, list);
    });
    for (const list of groups.values()) {
      for (const index of list) if (!listed.has(index)) { listed.add(index); hits.push({ index, hits: [] }); }
    }
    return { hits, recentCount };
  }
  const scored: { hit: SearchHit; score: number; rank: number; order: number }[] = [];
  entries.forEach((entry, index) => {
    if (!entry.enabled) return;
    const label = fuzzyMatch(entry.label, filter);
    const rank = recentRank(entry.id, recent);
    if (label) scored.push({ hit: { index, hits: label.hits }, score: label.score, rank, order: index });
    else if (entry.id) {
      const id = fuzzyMatch(entry.id, filter);
      if (id) scored.push({ hit: { index, hits: [] }, score: id.score - ID_COST, rank, order: index });
    }
  });
  scored.sort((a, b) => b.score - a.score || b.rank - a.rank || a.order - b.order);
  return { hits: scored.map(({ hit }) => hit), recentCount: 0 };
}

/** A level's rows: all of them (placeholders too) until a filter, then enabled matches by score. */
export function searchOptions(entries: readonly SearchEntry[], filter: string): SearchHit[] {
  if (!filter) return entries.map((_, index) => ({ index, hits: [] }));
  const scored: { hit: SearchHit; score: number }[] = [];
  entries.forEach((entry, index) => {
    if (!entry.enabled) return;
    const match = fuzzyMatch(entry.label, filter);
    if (match) scored.push({ hit: { index, hits: match.hits }, score: match.score });
  });
  return scored.sort((a, b) => b.score - a.score).map(({ hit }) => hit);
}

function recentRank(id: string | undefined, recent: readonly string[]): number {
  const at = id === undefined ? -1 : recent.indexOf(id);
  return at < 0 ? 0 : recent.length - at;
}

/** Known IDs only, deduplicated, at most eight (mod `PaletteHistory.Load`). */
export function loadHistory(saved: unknown, known: ReadonlySet<string>): string[] {
  const entries: string[] = [];
  if (!Array.isArray(saved)) return entries;
  for (const id of saved) {
    if (entries.length >= HISTORY_CAPACITY) break;
    if (typeof id === "string" && known.has(id) && !entries.includes(id)) entries.push(id);
  }
  return entries;
}

/** Move `id` to the front; null when nothing changed (mod `PaletteHistory.Track`). */
export function trackHistory(entries: readonly string[], id: string): string[] | null {
  if (!id || entries[0] === id) return null;
  return [id, ...entries.filter((each) => each !== id)].slice(0, HISTORY_CAPACITY);
}
