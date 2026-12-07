//! The Board view: a Trello-style board. The toolbar picks the
//! board (enabled boards and archives), searches cards, filters by assignee, edits
//! the key prefix in place and deletes an archive; `BoardLists` draws the lists,
//! `ArchiveList` the archived cards while **Archived** is on, and `CardWindow` the open card. The pane props hold the board and the open card, so
//! a task reader's "Open card" lands here. Moves show at once and settle when the
//! daemon answers; a failed change shows above the board.

import { createEffect, createMemo, createSignal, onSettled, Show } from "solid-js";
import { type AppContext, useApp } from "../../app/context";
import { type BoardChange, carriesArchive } from "../../app/services/boards";
import type { BoardCard, ProjectBoard } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { Icon } from "../../ui/kit/Icon";
import { confirmAction, openMenu } from "../../ui/kit/overlay";
import { Selector } from "../../ui/kit/Selector";
import { useValue } from "../../ui/reactive";
import { findView } from "../../workspace/layout";
import type { ViewDefinition, ViewProps } from "../registry";
import { ArchiveList } from "./ArchiveList";
import { BoardLists, InlineEntry } from "./BoardLists";
import { BoardDrag, type DragDrop } from "./boardDrag";
import {
  archivedCards,
  assigneeChoices,
  assigneeLabel,
  boardColumns,
  boardLabel,
  findCard,
  type PendingMove,
  shownBoard,
} from "./boardModel";
import { CardWindow } from "./CardWindow";
import { boardProject, type CardTarget, delegateCard, deleteCard, namedProjects, spawnCardWorker } from "./cardActions";
import { cardMenuItems, selectionMenuItems } from "./cardMenu";
import "./board.css";

export function toggleBoard(app: AppContext): void {
  const layout = app.workspace.layout.get();
  const board = layout && findView(layout, "board");
  if (board) app.workspace.close(board.id);
  else app.workspace.open("board");
}

function BoardView(props: ViewProps) {
  const app = useApp();
  const service = app.services.boards;
  const catalog = useValue(service.catalog.value);
  const loadError = useValue(service.catalog.error);
  const busy = useValue(service.busy);
  const sessions = useValue(app.hub.sessions);
  const [error, setError] = createSignal<string | null>(null);
  const [search, setSearch] = createSignal("");
  const [assignee, setAssignee] = createSignal<string | null>(null);
  const [pending, setPending] = createSignal<PendingMove | null>(null);
  const [prefixing, setPrefixing] = createSignal(false);
  /** The archived cards show in place of the lists. */
  const [archiveOpen, setArchiveOpen] = createSignal(false);
  /** Cards picked with Ctrl-click, for the selection's right-click menu. */
  const [selected, setSelected] = createSignal<ReadonlySet<string>>(new Set());
  const toggleSelected = (id: string) =>
    setSelected((current) => {
      const next = new Set(current);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  const clearSelection = () => {
    if (selected().size) setSelected(new Set<string>());
  };
  let lists: HTMLElement | undefined;
  let searchField: HTMLInputElement | undefined;
  let view!: HTMLElement;

  createEffect(
    () => props.visible(),
    (visible) => (visible ? service.watch() : undefined),
  );
  createEffect(
    () => props.visible() && archiveOpen(),
    (shown) => (shown ? service.watchArchive() : undefined),
  );

  const boards = () => catalog()?.boards ?? [];
  // A pane without a board (reopened, or a new layout) restores this device's last pick.
  const preferences = useValue(app.services.preferences.layers);
  const remembered = () => {
    const id = preferences().device.lastBoard;
    return typeof id === "string" ? id : undefined;
  };
  const remember = (id: string) => app.services.preferences.set("device", "lastBoard", id);
  const board = createMemo(() => shownBoard(boards(), props.pane.props.board, remembered()));
  const openCard = createMemo(() => {
    const id = props.pane.props.card;
    return id ? findCard(boards(), id) : undefined;
  });
  const writable = () => !!catalog()?.canWrite && !board()?.archived;
  const admin = () => !!catalog()?.canAdmin;
  const columns = createMemo(() => {
    const current = board();
    return current ? boardColumns(current, search(), assignee(), pending()) : [];
  });
  const archived = createMemo(() => {
    const current = board();
    return current && archiveOpen() ? archivedCards(current, search(), assignee()) : [];
  });
  /** Leaving the archive closes an archived card: the catalog stops carrying it. */
  const toggleArchive = () => {
    drag.cancel();
    clearSelection();
    if (archiveOpen() && openCard()?.card.archivedMs) closeCard();
    setArchiveOpen(!archiveOpen());
  };

  /** Switch boards (`PickBoard`): filters reset and any open card closes. */
  const pick = (id: string) => {
    drag.cancel();
    clearSelection();
    setSearch("");
    if (searchField) searchField.value = "";
    setAssignee(null);
    setPrefixing(false);
    remember(id);
    app.workspace.setProps(props.pane.id, { board: id, card: "" });
  };
  const showCard = (boardId: string, cardId: string) => {
    if (boardId !== board()?.id) {
      setSearch("");
      if (searchField) searchField.value = "";
      setAssignee(null);
      remember(boardId);
    }
    app.workspace.setProps(props.pane.id, { board: boardId, card: cardId });
  };
  const closeCard = () => app.workspace.setProps(props.pane.id, { card: "" });

  const edit = async (body: BoardChange) => {
    setError(null);
    try {
      await service.edit(body);
    } catch (failure) {
      setError(describeError(failure));
      throw failure;
    }
  };

  const drop = (move: DragDrop) => {
    const current = board();
    if (!current) return;
    const next: PendingMove =
      move.kind === "card"
        ? { kind: "card", cards: move.group, column: move.column, before: move.before }
        : { kind: "column", column: move.id, before: move.before };
    // One move saves at a time: a concurrent drop would clobber the optimistic view.
    if (unchanged(next) || service.busy.get()) return;
    setPending(next);
    // Each card goes before the same neighbour, in board order, so the group keeps its order.
    const save = async () => {
      if (move.kind === "column") {
        await edit({ action: "move-column", board: current.id, column: move.id, before: move.before });
        return;
      }
      const generation = app.hub.generation;
      for (const card of move.group) {
        if (generation !== app.hub.generation) {
          setError("Connection changed. Some selected cards were not moved.");
          return;
        }
        await edit({ action: "move-card", board: current.id, card, column: move.column, before: move.before });
      }
    };
    void save()
      .catch(() => {})
      .finally(() => setPending((shown) => (shown === next ? null : shown)));
  };
  /** A drop back where the item started changes nothing; the daemon would still log it. */
  const unchanged = (move: PendingMove): boolean => {
    const shown = columns();
    if (move.kind === "column") {
      const index = shown.findIndex((column) => column.id === move.column);
      return (shown[index + 1]?.id ?? "") === move.before;
    }
    // A group already in place may still be scattered; only a lone card is checked.
    if (move.cards.length !== 1) return false;
    const [id] = move.cards;
    const column = shown.find((each) => each.cards.some((card) => card.id === id));
    if (!column || column.id !== move.column) return false;
    const index = column.cards.findIndex((card) => card.id === id);
    return (column.cards[index + 1]?.id ?? "") === move.before;
  };

  const drag = new BoardDrag(
    () => lists,
    (kind, id, toggle) => {
      if (kind !== "card" || drag.suppressClick()) return;
      if (toggle && writable()) {
        toggleSelected(id);
        return;
      }
      clearSelection();
      showCard(board()!.id, id);
    },
    drop,
    // A grabbed card of a selection carries the whole selection along.
    (_kind, id) => {
      const picked = selected();
      const current = board();
      if (picked.size < 2 || !picked.has(id) || !current) return [id];
      return current.columns.flatMap((column) =>
        column.cards.flatMap((card) => (picked.has(card.id) ? [card.id] : [])),
      );
    },
  );

  // The board changed under a drag (`Accept`): the moved item is gone or no longer writable.
  createEffect(
    () => [board(), writable()] as const,
    ([current, canWrite]) => {
      const lost = drag.invalidate(
        (kind, id) =>
          !!canWrite &&
          !!current &&
          (kind === "column"
            ? current.columns.some((column) => column.id === id)
            : current.columns.some((column) => column.cards.some((card) => card.id === id))),
      );
      if (lost) setError("Move canceled. The card, column, or insertion point changed.");
    },
  );
  // Selected cards that leave the board, or a board that turns read-only, leave the selection.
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
  // A card that disappears closes its window; one on another board takes the board along.
  createEffect(
    () => [catalog(), props.pane.props.card ?? "", board()?.id, props.pane.id] as const,
    ([value, id, shown, pane]) => {
      if (!value || !id) return;
      const found = findCard(value.boards, id);
      if (!found) {
        setError("The open card was removed.");
        app.workspace.setProps(pane, { card: "" });
      } else if (found.board.id !== shown) {
        remember(found.board.id);
        app.workspace.setProps(pane, { board: found.board.id });
      }
    },
  );
  onSettled(() => {
    // Enter or Space on a focused card opens it (`CardTile`).
    const open = (event: Event) => {
      const current = board();
      if (current) showCard(current.id, (event as CustomEvent<string>).detail);
    };
    const select = (event: Event) => {
      if (writable()) toggleSelected((event as CustomEvent<string>).detail);
    };
    // Escape drops the selection unless a menu, dialog or open card takes it first.
    const dropSelection = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.defaultPrevented && selected().size && !props.pane.props.card) {
        clearSelection();
      }
    };
    view.addEventListener("board-open-card", open);
    view.addEventListener("board-select-card", select);
    view.addEventListener("keydown", dropSelection);
    const releaseTouch = drag.holdTouch(view);
    return () => {
      releaseTouch();
      view.removeEventListener("board-open-card", open);
      view.removeEventListener("board-select-card", select);
      view.removeEventListener("keydown", dropSelection);
      drag.cancel();
    };
  });

  /** A card's right-click menu: the card window's actions without opening it. */
  const cardMenu = (event: MouseEvent, card: BoardCard) => {
    const current = board();
    // A press that began a click or a drag (Ctrl-click on macOS) ends here.
    if (!current || drag.active) return;
    drag.cancel();
    event.preventDefault();
    const picked = selected();
    if (picked.size > 1 && picked.has(card.id) && writable()) {
      selectionMenu(event, current, picked);
      return;
    }
    const save = (body: BoardChange) => edit({ board: current.id, card: card.id, ...body });
    const target: CardTarget = { app, card, save, onError: setError };
    const projects = app.services.projects.catalog.value.get();
    openMenu(
      event.clientX,
      event.clientY,
      cardMenuItems({
        board: current,
        card,
        writable: writable(),
        admin: admin(),
        busy: service.busy.get(),
        assignees: assigneeChoices(current, app.hub.sessions.get()),
        project: boardProject(projects, current),
        projects: namedProjects(projects),
        open: () => showCard(current.id, card.id),
        save: (body) => void save(body).catch(() => {}),
        delegate: () => delegateCard(target),
        spawn: (project) => spawnCardWorker(target, project),
        archive: () => void save({ action: "archive-card" }).catch(() => {}),
        remove: () => deleteCard(target),
      }),
    );
  };

  /** The menu on a card of the selection: each change saves card by card, in board order. */
  const selectionMenu = (event: MouseEvent, current: ProjectBoard, picked: ReadonlySet<string>) => {
    const cards = current.columns.flatMap((column) =>
      column.cards.flatMap((card) => (picked.has(card.id) ? [card.id] : [])),
    );
    const generation = app.hub.generation;
    const saveAll = async (body: BoardChange) => {
      for (const id of cards) {
        // A reconnect between saves stops the rest: the board may have changed meanwhile.
        if (generation !== app.hub.generation) {
          setError("Connection changed. Some selected cards were not changed.");
          return;
        }
        await edit({ board: current.id, card: id, ...body });
      }
    };
    openMenu(
      event.clientX,
      event.clientY,
      selectionMenuItems({
        board: current,
        cards,
        admin: admin(),
        busy: service.busy.get(),
        assignees: assigneeChoices(current, app.hub.sessions.get()),
        saveAll: (body) => void saveAll(body).catch(() => {}),
        archiveAll: () =>
          void saveAll({ action: "archive-card" })
            .then(clearSelection)
            .catch(() => {}),
        removeAll: () =>
          confirmAction(
            "Delete cards",
            `Delete ${cards.length} cards with their comments and links?`,
            "Delete cards",
            () =>
              void saveAll({ action: "remove-card" })
                .then(clearSelection)
                .catch(() => {}),
            true,
          ),
        clear: clearSelection,
      }),
    );
  };

  const deleteArchive = () => {
    const current = board()!;
    const cards = current.columns.reduce((sum, column) => sum + column.cards.length, 0);
    const generation = app.hub.generation;
    confirmAction(
      "Delete archive",
      `Permanently delete ${boardLabel(boards(), current)} and its ${cards} remaining cards?`,
      "Delete archive",
      () => {
        if (generation === app.hub.generation)
          void edit({ action: "delete-archive", board: current.id, confirm: true }).catch(() => {});
        else setError("Connection changed. Reopen the archive before deleting it.");
      },
      true,
    );
  };

  const assigneeOptions = () => {
    const current = board();
    if (!current) return [];
    return [
      { value: null, label: "All assignees" },
      ...assigneeChoices(current, sessions()).map((choice) => ({
        value: choice.value as string | null,
        label: choice.label,
      })),
    ];
  };

  return (
    <section class="board-view" aria-label="Board" ref={view}>
      <Show
        when={board()}
        fallback={
          <div class="board-empty">
            {loadError() ??
              (catalog() ? "No visible boards. Enable a board in Project Edit → Boards." : "Loading boards…")}
          </div>
        }
      >
        {(current) => (
          <>
            <header class="board-bar">
              <div class="board-picker">
                <Selector
                  label="Board"
                  value={() => current().id}
                  onChange={pick}
                  options={() => boards().map((each) => ({ value: each.id, label: boardLabel(boards(), each) }))}
                />
              </div>
              <Show when={current().archived}>
                <span class="board-tag" title="Archived boards are read-only.">
                  <Icon slot="archive" /> Archived
                </span>
              </Show>
              <Show when={!current().archived && !catalog()?.canWrite}>
                <span class="board-tag" title="Your board access is read-only.">
                  Read-only
                </span>
              </Show>
              <Show when={admin() && !current().archived}>
                <Show
                  when={prefixing()}
                  fallback={
                    <button
                      type="button"
                      class="board-tag board-prefix"
                      title="Edit card key prefix"
                      disabled={busy()}
                      onClick={() => setPrefixing(true)}
                    >
                      Key prefix <strong>{current().prefix}</strong>
                    </button>
                  }
                >
                  <div class="board-prefix-edit">
                    <InlineEntry
                      initial={current().prefix}
                      placeholder="Key prefix"
                      compact
                      save={(text) =>
                        text === current().prefix
                          ? Promise.resolve()
                          : edit({ action: "set-prefix", board: current().id, text })
                      }
                      close={() => setPrefixing(false)}
                    />
                  </div>
                </Show>
              </Show>
              <span class="board-bar-spacer" />
              <button
                type="button"
                class={["board-tag", "board-archive-toggle", { active: archiveOpen() }]}
                aria-pressed={archiveOpen() ? "true" : "false"}
                title={archiveOpen() ? "Back to the lists" : "Show archived cards"}
                onClick={toggleArchive}
              >
                <Icon slot="archive" /> Archived
              </button>
              <label class="board-search">
                <Icon slot="search" />
                <input
                  ref={searchField}
                  type="search"
                  class="input"
                  placeholder="Search cards…"
                  aria-label="Search cards"
                  spellcheck={false}
                  autocomplete="off"
                  onInput={(event) => setSearch(event.currentTarget.value)}
                />
              </label>
              <div class="board-filter">
                <Selector
                  label="Assignee filter"
                  value={assignee}
                  placeholder={assignee() === null ? "All assignees" : assigneeLabel(assignee()!)}
                  onChange={setAssignee}
                  options={assigneeOptions}
                />
              </div>
              <Show when={current().archived && admin()}>
                <button type="button" class="btn danger" disabled={busy()} onClick={deleteArchive}>
                  Delete archive…
                </button>
              </Show>
            </header>
            <Show when={error()}>
              {(message) => (
                <div class="board-error" role="alert">
                  <span>{message()}</span>
                  <button
                    type="button"
                    class="board-icon-button"
                    aria-label="Dismiss"
                    title="Dismiss"
                    onClick={() => setError(null)}
                  >
                    <Icon slot="cross" />
                  </button>
                </div>
              )}
            </Show>
            <Show
              when={archiveOpen()}
              fallback={
                <BoardLists
                  board={current()}
                  columns={columns()}
                  writable={writable()}
                  admin={admin()}
                  busy={busy()}
                  drag={drag}
                  edit={edit}
                  cardMenu={cardMenu}
                  selected={selected()}
                  ref={(element) => {
                    lists = element;
                  }}
                />
              }
            >
              <ArchiveList
                cards={archived()}
                loaded={carriesArchive(catalog())}
                filtered={!!search().trim() || assignee() !== null}
                writable={writable()}
                busy={busy()}
                open={(card) => showCard(current().id, card)}
                restore={(card) => void edit({ action: "restore-card", board: current().id, card }).catch(() => {})}
              />
            </Show>
            {/* Keyed by card ID: a catalog refresh updates the window instead of remounting its drafts. */}
            <Show when={openCard()?.card.id} keyed>
              {(_id) => (
                <CardWindow
                  boards={boards()}
                  board={openCard()!.board}
                  card={openCard()!.card}
                  writable={!!catalog()?.canWrite && !openCard()!.board.archived && !openCard()!.card.archivedMs}
                  restorable={!!catalog()?.canWrite && !openCard()!.board.archived}
                  admin={admin()}
                  busy={busy()}
                  edit={edit}
                  onError={setError}
                  openCard={showCard}
                  close={closeCard}
                />
              )}
            </Show>
          </>
        )}
      </Show>
    </section>
  );
}

export const boardView: ViewDefinition = { id: "board", title: () => "Board", icon: "board", component: BoardView };
