/**
 * Delta board reads. A reply with `delta` lists every board and column, every card's place
 * (`cardIds`, `archivedCardIds`) and only the cards changed since the held catalog's
 * revision; the held catalog supplies the rest. Content never travels twice.
 */
import type { BoardCard, BoardCatalog } from "../../protocol/gen/slopworld_pb";

/** Every card a catalog carries, by ID, archived ones too. */
function cardsById(catalog: BoardCatalog): Map<string, BoardCard> {
  const cards = new Map<string, BoardCard>();
  for (const board of catalog.boards) {
    for (const column of board.columns) {
      for (const card of column.cards) cards.set(card.id, card);
      for (const card of column.archivedCards) cards.set(card.id, card);
    }
  }
  return cards;
}

/**
 * The held catalog brought up to a delta reply, as a complete catalog. Undefined when the
 * reply places a card neither it nor the held catalog carries (a board shown again, say):
 * the caller then reads in full.
 */
export function applyDelta(held: BoardCatalog, reply: BoardCatalog): BoardCatalog | undefined {
  const carried = cardsById(reply);
  const known = cardsById(held);
  const place = (ids: readonly string[]): BoardCard[] | undefined => {
    const cards: BoardCard[] = [];
    for (const id of ids) {
      const card = carried.get(id) ?? known.get(id);
      if (!card) return undefined;
      cards.push(card);
    }
    return cards;
  };
  const boards = [];
  for (const board of reply.boards) {
    const columns = [];
    for (const column of board.columns) {
      const cards = place(column.cardIds);
      const archivedCards = place(column.archivedCardIds);
      if (!cards || !archivedCards) return undefined;
      columns.push({ ...column, cards, archivedCards, cardIds: [], archivedCardIds: [] });
    }
    boards.push({ ...board, columns });
  }
  return { ...reply, boards, delta: false };
}
