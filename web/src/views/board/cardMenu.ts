//! The rows of a card's right-click menu: the actions the board already has for a
//! card (open it, the card window's list, assignee and priority selectors, and its
//! Actions column). Pure: `BoardView` supplies the state and what each row runs.

import type { BoardChange } from "../../app/services/boards";
import type { BoardCard, ProjectBoard } from "../../protocol/gen/slopworld_pb";
import type { MenuItem } from "../../ui/kit/overlay";
import { type Choice, PRIORITIES } from "./boardModel";

export interface CardMenuContext {
  readonly board: ProjectBoard;
  readonly card: BoardCard;
  /** The board accepts changes (not read-only or archived). */
  readonly writable: boolean;
  readonly admin: boolean;
  /** Another board change is being saved; the board takes one at a time. */
  readonly busy: boolean;
  readonly assignees: readonly Choice[];
  /** The board's own project, or the named projects to pick a worker's project from. */
  readonly project: string | undefined;
  readonly projects: readonly string[];
  open(): void;
  /** Save one change to this card; failures show above the board. */
  save(body: BoardChange): void;
  delegate(): void;
  spawn(project: string): void;
  remove(): void;
}

const SEPARATOR: MenuItem = { label: "", separator: true };

export function cardMenuItems(context: CardMenuContext): MenuItem[] {
  const open: MenuItem = { label: "Open card", run: context.open };
  if (!context.writable) return [open];

  const { card, board } = context;
  const column = board.columns.find((each) => each.cards.some((item) => item.id === card.id))?.id;
  const disabled = context.busy;
  const tip = disabled ? "Wait for the current change to save." : undefined;
  /** One row per choice, the current one ticked; picking it again saves nothing. */
  const pick = (choices: readonly Choice[], current: string | undefined, change: (value: string) => BoardChange) =>
    choices.map(
      (choice): MenuItem => ({
        label: choice.label,
        checked: choice.value === current,
        run: () => {
          if (choice.value !== current) context.save(change(choice.value));
        },
      }),
    );

  const items: MenuItem[] = [
    open,
    SEPARATOR,
    {
      label: "Move to list",
      disabled,
      tip,
      children: () =>
        pick(
          board.columns.map((each) => ({ value: each.id, label: each.name })),
          column,
          (destination) => ({ action: "move-card", column: destination }),
        ),
    },
    {
      label: "Assign to",
      disabled,
      tip,
      children: () => pick(context.assignees, card.assignee, (assignee) => ({ action: "assign", text: assignee })),
    },
    {
      label: "Priority",
      disabled,
      tip,
      children: () => pick(PRIORITIES, card.priority, (priority) => ({ action: "priority", text: priority })),
    },
    SEPARATOR,
    { label: "Delegate to agent", disabled, tip, run: context.delegate },
    context.project
      ? { label: "Spawn worker", disabled, tip, run: () => context.spawn(context.project!) }
      : {
          label: "Spawn worker",
          disabled,
          tip,
          children: () => context.projects.map((name): MenuItem => ({ label: name, run: () => context.spawn(name) })),
        },
  ];
  if (context.admin) items.push(SEPARATOR, { label: "Delete card…", danger: true, disabled, tip, run: context.remove });
  return items;
}
