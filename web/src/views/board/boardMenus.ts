//! Opens a card's right-click menu, or the selection's when the card is one of several
//! picked, and runs its rows against the board. `cardMenu.ts` builds the rows.

import type { AppContext } from "../../app/context";
import type { BoardChange } from "../../app/services/boards";
import type { BoardCard, ProjectBoard } from "../../protocol/gen/slopworld_pb";
import { confirmAction, openMenu } from "../../ui/kit/overlay";
import { assigneeChoices, inBoardOrder } from "./boardModel";
import type { CardSelection } from "./boardSelection";
import { boardProject, type CardTarget, deleteCard, namedProjects, quietly, spawnCardWorker } from "./cardActions";
import { cardMenuItems, selectionMenuItems } from "./cardMenu";

export interface BoardMenuContext {
  readonly app: AppContext;
  readonly board: ProjectBoard;
  readonly writable: boolean;
  readonly admin: boolean;
  readonly selection: CardSelection;
  /** Save one change; a failure shows above the board and still rejects. */
  edit(body: BoardChange): Promise<void>;
  /** One change per card, in order; a reconnect between saves stops the rest with `stopped`. */
  editEach(cards: readonly string[], change: (card: string) => BoardChange, stopped: string): Promise<void>;
  showCard(boardId: string, cardId: string): void;
  onError(message: string | null): void;
}

/** A card's right-click menu: the card window's actions without opening it. */
export function openCardMenu(context: BoardMenuContext, event: MouseEvent, card: BoardCard): void {
  const { app, board } = context;
  event.preventDefault();
  const picked = context.selection.selected();
  if (picked.size > 1 && picked.has(card.id) && context.writable) {
    openSelectionMenu(context, event, picked);
    return;
  }
  const save = (body: BoardChange) => context.edit({ board: board.id, card: card.id, ...body });
  const target: CardTarget = { app, card, save, onError: context.onError };
  const projects = app.services.projects.catalog.value.get();
  openMenu(
    event.clientX,
    event.clientY,
    cardMenuItems({
      board,
      card,
      writable: context.writable,
      admin: context.admin,
      busy: app.services.boards.busy.get(),
      assignees: assigneeChoices(board, app.hub.sessions.get()),
      project: boardProject(projects, board),
      projects: namedProjects(projects),
      open: () => context.showCard(board.id, card.id),
      save: quietly(save),
      spawn: (project) => spawnCardWorker(target, project),
      archive: () => quietly(save)({ action: "archive-card" }),
      remove: () => deleteCard(target),
    }),
  );
}

/** The menu on a card of the selection: each change saves card by card, in board order. */
function openSelectionMenu(context: BoardMenuContext, event: MouseEvent, picked: ReadonlySet<string>): void {
  const { app, board, selection } = context;
  const cards = inBoardOrder(board, picked);
  const saveAll = (body: BoardChange) =>
    context.editEach(
      cards,
      (card) => ({ board: board.id, card, ...body }),
      "Connection changed. Some selected cards were not changed.",
    );
  openMenu(
    event.clientX,
    event.clientY,
    selectionMenuItems({
      board,
      cards,
      admin: context.admin,
      busy: app.services.boards.busy.get(),
      assignees: assigneeChoices(board, app.hub.sessions.get()),
      saveAll: quietly(saveAll),
      archiveAll: () =>
        void saveAll({ action: "archive-card" })
          .then(selection.clear)
          .catch(() => {}),
      removeAll: () =>
        confirmAction(
          "Delete cards",
          `Delete ${cards.length} cards with their comments and links?`,
          "Delete cards",
          () =>
            void saveAll({ action: "remove-card" })
              .then(selection.clear)
              .catch(() => {}),
          true,
        ),
      clear: selection.clear,
    }),
  );
}
