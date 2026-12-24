//! Which card keys printed in a terminal are links, judged by the board catalog already in
//! memory: nothing here reads from the daemon. Opening one is `openCard` (`inbox/links.ts`).

import type { BoardCard, BoardCatalog } from "../../protocol/gen/slopworld_pb";
import { resolveCard } from "../board/boardModel";

const prefixOf = (key: string) => key.slice(0, key.lastIndexOf("-"));

/**
 * Whether a word shaped like a card key may name a card: its prefix is one the boards use,
 * or used before a re-key. Any may while no catalog is read; the lookup then decides.
 */
export function mayNameCard(catalog: BoardCatalog | null, key: string): boolean {
  if (!catalog) return true;
  const prefix = prefixOf(key);
  return catalog.boards.some(
    (board) =>
      board.prefix === prefix ||
      board.columns.some((column) =>
        column.cards.some((card) => card.previousKeys.some((previous) => prefixOf(previous) === prefix)),
      ),
  );
}

/** The card a key names in the held catalog. */
export function knownCard(catalog: BoardCatalog | null, key: string): BoardCard | undefined {
  return catalog && mayNameCard(catalog, key) ? resolveCard(catalog.boards, undefined, key)?.card : undefined;
}
