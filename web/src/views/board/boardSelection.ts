//! The board's Ctrl-click card selection, for dragging and right-clicking several cards at
//! once. Cards that leave the board, and every card once the board turns read-only, leave
//! the selection.

import { type Accessor, createEffect, createSignal } from "solid-js";
import type { ProjectBoard } from "../../protocol/gen/slopworld_pb";

export interface CardSelection {
  readonly selected: Accessor<ReadonlySet<string>>;
  toggle(id: string): void;
  clear(): void;
}

export function useCardSelection(
  board: Accessor<ProjectBoard | undefined>,
  writable: Accessor<boolean>,
): CardSelection {
  const [selected, setSelected] = createSignal<ReadonlySet<string>>(new Set());
  createEffect(
    () => [board(), writable(), selected()] as const,
    ([current, canWrite, shown]) => {
      if (!shown.size) return;
      const present = new Set(
        canWrite && current ? current.columns.flatMap((column) => column.cards.map((card) => card.id)) : [],
      );
      const kept = [...shown].filter((id) => present.has(id));
      if (kept.length !== shown.size) setSelected(new Set(kept));
    },
  );
  return {
    selected,
    toggle: (id) =>
      setSelected((current) => {
        const next = new Set(current);
        if (!next.delete(id)) next.add(id);
        return next;
      }),
    clear: () => {
      if (selected().size) setSelected(new Set<string>());
    },
  };
}
