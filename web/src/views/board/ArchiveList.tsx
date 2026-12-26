//! The board's archived cards, in place of its lists while **Archived** is on: newest
//! first, each with the list it left and when. A row opens the card read-only; Restore
//! puts it back at the end of that list. The toolbar's search and assignee filters apply.

import type { JSX } from "@solidjs/web";
import { For, Show } from "solid-js";
import { Icon } from "../../ui/kit/Icon";
import { useLocalTime } from "../../ui/localTime";
import { relativeTime } from "../tasks/feed";
import { type ArchivedCard, assigneeLabel, labelHue } from "./boardModel";

export function ArchiveList(props: {
  cards: readonly ArchivedCard[];
  /** The catalog carries archived cards yet; until then the list is loading. */
  loaded: boolean;
  filtered: boolean;
  writable: boolean;
  busy: boolean;
  open: (card: string) => void;
  restore: (card: string) => void;
}): JSX.Element {
  return (
    <div class="board-archive" role="region" aria-label="Archived cards">
      <Show
        when={props.cards.length}
        fallback={
          <div class="board-empty">
            {!props.loaded
              ? "Loading archived cards…"
              : props.filtered
                ? "No archived cards match."
                : "No archived cards. Archive a card from its menu or a whole list from the list menu."}
          </div>
        }
      >
        <ul class="board-archive-rows">
          <For each={props.cards} keyed={(item) => item.card.id}>
            {(item) => <ArchiveRow item={item()} {...props} />}
          </For>
        </ul>
      </Show>
    </div>
  );
}

function ArchiveRow(props: {
  item: ArchivedCard;
  writable: boolean;
  busy: boolean;
  open: (card: string) => void;
  restore: (card: string) => void;
}): JSX.Element {
  const localTime = useLocalTime();
  const card = () => props.item.card;
  const when = () => Number(card().archivedMs);
  return (
    <li class="board-archive-row">
      <button type="button" class="board-archive-open" onClick={() => props.open(card().id)}>
        <span class="board-archive-key">{card().key}</span>
        <span class="board-archive-title">{card().title}</span>
        <span class="board-archive-traits">
          <For each={card().labels}>
            {(label) => (
              <span class="board-label" style={{ "--label-hue": labelHue(label) }}>
                {label}
              </span>
            )}
          </For>
          <Show when={card().assignee}>
            <span class="board-archive-meta">{assigneeLabel(card().assignee)}</span>
          </Show>
        </span>
        <span class="board-archive-meta" title={localTime(when())}>
          from {props.item.column} · {relativeTime(when())}
        </span>
      </button>
      <Show when={props.writable}>
        <button
          type="button"
          class="btn"
          disabled={props.busy}
          title={`Put it back at the end of ${props.item.column}`}
          onClick={() => props.restore(card().id)}
        >
          <Icon slot="refresh" /> Restore
        </button>
      </Show>
    </li>
  );
}
