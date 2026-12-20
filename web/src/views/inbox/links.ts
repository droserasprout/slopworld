//! Context links of decisions (`FlowLink`): which ones open a pane here, and how.
//! A worktree opens in Git with its branch diff; tasks and cards open their own views. Run
//! pages come with the run views; until then a run, agent or check link is a label.

import type { AppContext } from "../../app/context";
import type { BrowseScope } from "../../app/services/projects";
import type { Decision, FlowLink } from "../../protocol/gen/slopworld_pb";
import { showNotice } from "../../ui/kit/notice";
import { diffCommitted } from "../git/gitDiffs";
import { openTask } from "../tasks/taskActions";

/** Whether a link opens something in this client. */
export function linkOpens(link: Pick<FlowLink, "kind">): boolean {
  return link.kind === "task" || link.kind === "card" || link.kind === "worktree";
}

/** A decision's context: its `about` links, then its run when `about` does not name it. */
export function decisionLinks(decision: Pick<Decision, "about" | "run">): FlowLink[] {
  const links = [...decision.about];
  const run = decision.run;
  if (run && !links.some((link) => link.kind === "run" && link.id === run)) {
    links.push({ $typeName: "slopworld.FlowLink", kind: "run", id: run, label: run });
  }
  return links;
}

/** The checkout a worktree reference names: its ID, else its name within the project. */
export function worktreeScope(
  scopes: readonly BrowseScope[],
  reference: string,
  projectId?: string,
): BrowseScope | undefined {
  return (
    scopes.find((scope) => scope.worktree === reference) ??
    scopes.find((scope) => scope.name === reference && (!projectId || scope.projectId === projectId))
  );
}

/** Show a worktree in the Git tab and open its branch diff when it has commits ahead. */
function openWorktree(app: AppContext, reference: string, label: string, projectId?: string): void {
  const { projects, git } = app.services;
  const scope = worktreeScope(projects.scopes.get(), reference, projectId);
  if (!scope) {
    showNotice(`Worktree ${label || reference} is not among this daemon's checkouts`, "danger");
    return;
  }
  projects.showProject(scope.project);
  app.workspace.revealSidebarTab("git");
  // The Git tab reads its checkouts itself; this read only decides whether there is a diff.
  void git.fetch(scope).then(
    () => {
      if (git.known(scope.key)?.parent?.section) diffCommitted(app, scope);
    },
    () => {},
  );
}

/** Open what a link names; a card link may carry the card's key or its ID. */
export function openFlowLink(app: AppContext, link: FlowLink, projectId?: string): void {
  if (link.kind === "task") {
    openTask(app, link.id);
    return;
  }
  if (link.kind === "worktree") {
    openWorktree(app, link.id, link.label, projectId);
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
