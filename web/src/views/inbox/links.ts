//! Links of decisions and runs (`FlowLink`): which ones open a pane here, and how.
//! A worktree opens in Git with its branch diff; tasks and cards open their own views, a run its
//! run page (`run` view), a flow (`PROJECT/NAME`) its flow page, a decision the Inbox at it, an
//! agent its terminal. A card link may name a card by key, which only the board catalog
//! resolves: the link waits for the catalog instead of handing the board a key for an ID. A
//! check link is a label.

import type { AppContext } from "../../app/context";
import type { BoardsService } from "../../app/services/boards";
import type { BrowseScope } from "../../app/services/projects";
import type { BoardCatalog, Decision, FlowLink } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { showNotice } from "../../ui/kit/notice";
import { openTerminal } from "../agents/sessionUi";
import { resolveCard } from "../board/boardModel";
import { showCheckout } from "../browse/codeScreen";
import { diffCommitted } from "../git/gitDiffs";
import { openTask } from "../tasks/taskActions";

/** Whether a link opens something in this client. */
export function linkOpens(link: Pick<FlowLink, "kind">): boolean {
  return OPENS.has(link.kind);
}

const OPENS: ReadonlySet<string> = new Set(["task", "card", "worktree", "run", "flow", "decision", "agent"]);

/** Open a run's page; opening it again brings the open page forward. */
export function openRun(app: AppContext, id: string): void {
  app.workspace.open("run", { id }, { reuseBy: ["id"] });
}

/** The project ID and flow name a flow link's `PROJECT/NAME` names; null for another form. */
export function flowLinkTarget(id: string): { project: string; name: string } | null {
  const slash = id.indexOf("/");
  if (slash <= 0 || slash === id.length - 1 || id.indexOf("/", slash + 1) !== -1) return null;
  return { project: id.slice(0, slash), name: id.slice(slash + 1) };
}

/** Open a flow's page; opening it again brings the open page forward. */
function openFlowPage(app: AppContext, link: FlowLink): void {
  const target = flowLinkTarget(link.id);
  if (target) app.workspace.open("flow", target, { reuseBy: ["project", "name"] });
  else showNotice(`Flow ${link.label || link.id} cannot be opened`, "danger");
}

/** Navigations to a decision: each scrolls to it once, even to the same decision again. */
let navigations = 0;

/** Open the Inbox at one decision. */
export function openDecision(app: AppContext, id: string | undefined): void {
  app.workspace.open("inbox", id ? { decision: id, nav: String(++navigations) } : {}, { reuseBy: [] });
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

/** Show a worktree in Code and open its branch diff when it has commits ahead. */
function openWorktree(app: AppContext, reference: string, label: string, projectId?: string): void {
  const { projects, git } = app.services;
  const scope = worktreeScope(projects.scopes.get(), reference, projectId);
  if (!scope) {
    showNotice(`Worktree ${label || reference} is not among this daemon's checkouts`, "danger");
    return;
  }
  projects.showProject(scope.project);
  showCheckout(app, scope, "git");
  // The Code screen reads its checkouts itself; this read only decides whether there is a diff.
  void git.fetch(scope).then(
    () => {
      if (git.known(scope.key)?.parent?.section) diffCommitted(app, scope);
    },
    () => {},
  );
}

/** Where a card is; an archived one shows only in the board's archive. */
interface CardPlace {
  readonly board: string;
  readonly card: string;
  readonly archived: boolean;
}

/** The place of the card a reference (ID, key or earlier key) names in a catalog. */
function placeIn(catalog: BoardCatalog | null, reference: string): CardPlace | null {
  const found = resolveCard(catalog?.boards ?? [], undefined, reference);
  return found ? { board: found.board.id, card: found.card.id, archived: found.card.archivedMs > 0n } : null;
}

/**
 * The card a link names, by ID or key. A card the held catalog lacks (or a catalog not read
 * yet) is looked up again after a fresh read, which the Board needs to show it, then alone
 * among the archived cards, which the catalog leaves out. A failed read throws.
 */
export async function resolveCardLink(
  boards: Pick<BoardsService, "catalog" | "readCard">,
  reference: string,
): Promise<CardPlace | null> {
  const { catalog } = boards;
  const known = placeIn(catalog.value.get(), reference);
  if (known) return known;
  const release = catalog.retain();
  try {
    await catalog.refresh();
  } finally {
    release();
  }
  const found = placeIn(catalog.value.get(), reference);
  if (found) return found;
  const failure = catalog.error.get();
  if (failure) throw new Error(failure);
  return placeIn(await boards.readCard(reference), reference);
}

/** Open a card by ID or key, in the board's archive when it is archived. */
export function openCard(app: AppContext, reference: string, name = reference): void {
  const endpoint = app.hub.endpointIdentity.get();
  void resolveCardLink(app.services.boards, reference).then(
    (found) => {
      // Another daemon's boards answered: the link was about this one's.
      if (endpoint !== app.hub.endpointIdentity.get()) return;
      if (found) {
        const { board, card, archived } = found;
        app.workspace.open("board", { board, card, archive: archived ? "1" : "" }, { reuseBy: [] });
      } else showNotice(`Card ${name} is not on this daemon's boards`, "danger");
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
  if (link.kind === "run") {
    openRun(app, link.id);
    return;
  }
  if (link.kind === "flow") {
    openFlowPage(app, link);
    return;
  }
  if (link.kind === "decision") {
    openDecision(app, link.id);
    return;
  }
  if (link.kind === "agent") {
    openTerminal(app, link.id);
    return;
  }
  if (link.kind === "card") openCard(app, link.id, link.label || link.id);
}
