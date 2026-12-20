//! Context links of decisions (`FlowLink`): which ones open a pane here, and how.
//! Run pages come with the run views; until then a run, worktree, agent or check link is a label.

import type { AppContext } from "../../app/context";
import type { FlowLink } from "../../protocol/gen/slopworld_pb";
import { openTask } from "../tasks/taskActions";

/** Whether a link opens something in this client. */
export function linkOpens(link: Pick<FlowLink, "kind">): boolean {
  return link.kind === "task" || link.kind === "card";
}

/** Open what a link names; a card link may carry the card's key or its ID. */
export function openFlowLink(app: AppContext, link: FlowLink): void {
  if (link.kind === "task") {
    openTask(app, link.id);
    return;
  }
  if (link.kind !== "card") return;
  const boards = app.services.boards.catalog.value.get()?.boards ?? [];
  for (const board of boards) {
    for (const column of board.columns) {
      const card = column.cards.find((each) => each.id === link.id || each.key === link.id);
      if (card) {
        app.workspace.open("board", { board: board.id, card: card.id }, { reuseBy: [] });
        return;
      }
    }
  }
  app.workspace.open("board", { card: link.id }, { reuseBy: [] });
}
