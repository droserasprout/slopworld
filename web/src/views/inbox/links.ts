//! Context links of decisions (`FlowLink`): which ones open a pane here, and how.
//! A worktree opens in Git with its branch diff; tasks and cards open their own views. A card
//! link may name a card by key, which only the board catalog resolves: the link waits for the
//! catalog instead of handing the board a key for an ID. Run pages come with the run views;
//! until then a run, agent or check link is a label.

import type { AppContext } from "../../app/context";
import type { BrowseScope } from "../../app/services/projects";
import type { Resource } from "../../hub/resource";
import type { BoardCatalog, Decision, FlowLink } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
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

/**
 * The checkout a worktree reference names within the decision's project: its ID, else its
 * name. IDs repeat across projects (each has a `main`), so with a project both lookups stay
 * inside it; without one, the first match anywhere.
 */
export function worktreeScope(
  scopes: readonly BrowseScope[],
  reference: string,
  projectId?: string,
): BrowseScope | undefined {
  const candidates = projectId ? scopes.filter((scope) => scope.projectId === projectId) : scopes;
  return (
    candidates.find((scope) => scope.worktree === reference) ?? candidates.find((scope) => scope.name === reference)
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

/** The board and card a card reference (ID or key) names in a catalog. */
function findCard(catalog: BoardCatalog | null, reference: string): { board: string; card: string } | null {
  for (const board of catalog?.boards ?? []) {
    for (const column of board.columns) {
      const card = column.cards.find((each) => each.id === reference || each.key === reference);
      if (card) return { board: board.id, card: card.id };
    }
  }
  return null;
}

/**
 * The board and card a card link names, by ID or key. A card the held catalog lacks (or a
 * catalog not read yet) is looked up again after a fresh read; a failed read throws.
 */
export async function resolveCardLink(
  catalog: Resource<BoardCatalog>,
  reference: string,
): Promise<{ board: string; card: string } | null> {
  const known = findCard(catalog.value.get(), reference);
  if (known) return known;
  const release = catalog.retain();
  try {
    await catalog.refresh();
  } finally {
    release();
  }
  const found = findCard(catalog.value.get(), reference);
  if (found) return found;
  const failure = catalog.error.get();
  if (failure) throw new Error(failure);
  return null;
}

function openCard(app: AppContext, link: FlowLink): void {
  const endpoint = app.hub.endpointIdentity.get();
  const name = link.label || link.id;
  void resolveCardLink(app.services.boards.catalog, link.id).then(
    (found) => {
      // Another daemon's boards answered: the link was about this one's.
      if (endpoint !== app.hub.endpointIdentity.get()) return;
      if (found) app.workspace.open("board", found, { reuseBy: [] });
      else showNotice(`Card ${name} is not on this daemon's boards`, "danger");
    },
    (failure: unknown) => showNotice(`Card ${name} could not be found: ${describeError(failure)}`, "danger"),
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
  if (link.kind === "card") openCard(app, link);
}
