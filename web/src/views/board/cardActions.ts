//! The card actions the card window's Actions column and a card's right-click menu
//! share: Delegate to agent, Spawn worker and Delete card. Each acts on one card
//! through the view's `save`, which shows a failed change above the board.
//! `cardMenu.ts` owns the menu's rows; `CardWindow` owns the window.

import type { AppContext } from "../../app/context";
import type { BoardChange } from "../../app/services/boards";
import type { BoardCard, ProjectBoard } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { confirmAction } from "../../ui/kit/overlay";
import { openAssignmentDialog, openWorkerDialog } from "../agents/TaskDialogs";

/**
 * Save without waiting on the outcome: the board's `edit` already shows a failure above
 * the board, so the rejection only stops callers that chain on success.
 */
export function quietly<T>(save: (body: T) => Promise<unknown>): (body: T) => void {
  return (body) => void save(body).catch(() => {});
}

export interface CardTarget {
  readonly app: AppContext;
  readonly card: BoardCard;
  /** Saves one change to this card; the caller adds the board and card IDs. */
  readonly save: (body: BoardChange) => Promise<void>;
  readonly onError: (message: string | null) => void;
}

interface NamedProject {
  readonly project: { readonly id?: string; readonly name?: string };
}

/** The name of the project a board belongs to, when the catalog knows one. */
export function boardProject(
  projects: readonly NamedProject[] | null | undefined,
  board: ProjectBoard,
): string | undefined {
  return (projects ?? []).find(({ project }) => project.id === board.id)?.project.name;
}

/** Projects a worker can be spawned in, for a board without a project of its own. */
export function namedProjects(projects: readonly NamedProject[] | null | undefined): string[] {
  return (projects ?? []).flatMap(({ project }) => (project.name ? [project.name] : []));
}

/** A task prefilled from the card: its title, then its description. */
export function cardBrief(card: BoardCard, description: string = card.description): string {
  return [card.title, description.trim()].filter(Boolean).join("\n\n");
}

/** Link a task created from the card back to it. */
function attachTask(target: CardTarget): (task: string) => void {
  return (task) =>
    void target
      .save({ action: "link", kind: "task", text: task })
      .catch((failure) => target.onError(`Could not attach task ${task}. ${describeError(failure)}`));
}

export function delegateCard(target: CardTarget, body: string = cardBrief(target.card)): void {
  openAssignmentDialog(target.card.assignee, { body, created: attachTask(target) });
}

export function spawnCardWorker(target: CardTarget, project: string, body: string = cardBrief(target.card)): void {
  openWorkerDialog(project, undefined, { body, created: attachTask(target) });
}

/** Ask, then delete; a reconnect while the question is open cancels the deletion. */
export function deleteCard(target: CardTarget): void {
  const generation = target.app.hub.generation;
  confirmAction(
    "Delete card",
    "Delete this card with its comments and links?",
    "Delete card",
    () => {
      if (generation === target.app.hub.generation) quietly(target.save)({ action: "remove-card" });
      else target.onError("Connection changed. Reopen the card before deleting it.");
    },
    true,
  );
}
