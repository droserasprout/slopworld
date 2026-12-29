//! Board rules without the view: assignee choices, the filtered board with a pending
//! move applied until the daemon answers, card link resolution, link labels and
//! suggestions, and the archived cards a board lists.

import { HOST, taskStatus, taskSummary } from "../../app/services/tasks";
import type { BoardCard, BoardLink, ProjectBoard, SessionView, Task } from "../../protocol/gen/slopworld_pb";
import { sessionRole } from "../../sidebar/tree/policy";
import type { MenuItem } from "../../ui/kit/overlay";

/** Link kinds the editor always offers, before any kinds the board already uses. */
const LINK_KINDS = ["worktree", "task", "card", "branch", "file", "url"] as const;

/** A column as the board draws it: the filtered and optimistically moved cards. */
export interface ColumnView {
  readonly id: string;
  readonly name: string;
  /** What land and prime treat the column as; empty when untyped. */
  readonly role: string;
  readonly cards: readonly BoardCard[];
  /** Cards before filtering, for counts and the remove-empty rule. */
  readonly total: number;
}

/** Column roles in board order with their labels; the daemon accepts the same set. */
const COLUMN_ROLES: readonly { readonly role: string; readonly label: string }[] = [
  { role: "backlog", label: "Backlog" },
  { role: "ready", label: "Ready" },
  { role: "in_progress", label: "In progress" },
  { role: "review", label: "Review" },
  { role: "blocked", label: "Blocked" },
  { role: "done", label: "Done" },
];

export function roleLabel(role: string): string {
  return COLUMN_ROLES.find((each) => each.role === role)?.label ?? role;
}

/**
 * The Role submenu of a column: each role ticked when the column holds it, and
 * disabled with the holder named when another column does. The daemon refuses a held
 * role rather than moving it, so the menu never offers that.
 */
export function columnRoleItems(
  column: { readonly id: string; readonly role: string },
  columns: readonly { readonly id: string; readonly name: string; readonly role: string }[],
  set: (role: string) => void,
): MenuItem[] {
  const items: MenuItem[] = COLUMN_ROLES.map(({ role, label }) => {
    const holder = columns.find((each) => each.role === role && each.id !== column.id);
    return {
      label,
      checked: column.role === role,
      disabled: !!holder,
      tip: holder ? `${holder.name} has this role. Clear it there first.` : undefined,
      run: () => {
        if (column.role !== role) set(role);
      },
    };
  });
  items.push({ label: "No role", checked: !column.role, run: () => column.role && set("") });
  return items;
}

export interface CardRef {
  readonly board: ProjectBoard;
  readonly card: BoardCard;
}

export interface Choice {
  readonly value: string;
  readonly label: string;
}

/** `Unassigned`, `You` for the host, otherwise the name. */
export function assigneeLabel(name: string): string {
  return name === "" ? "Unassigned" : name === HOST ? "You" : name;
}

/**
 * Assignee choices: Unassigned, You, agents before workers (by
 * name), then names already on the board's cards.
 */
export function assigneeChoices(board: ProjectBoard, sessions: readonly SessionView[]): Choice[] {
  const choices: Choice[] = [];
  const seen = new Set<string>();
  const add = (value: string, label: string) => {
    if (seen.has(value)) return;
    seen.add(value);
    choices.push({ value, label });
  };
  add("", "Unassigned");
  add(HOST, "You");
  // Only agents and workers take cards, classified as the sidebar does: host shells
  // and errands are sessions too, but nobody to assign work to.
  const assignable = sessions
    .map((session) => ({ name: session.name, worker: sessionRole(session) === "worker", role: sessionRole(session) }))
    .filter(({ role }) => role === "agent" || role === "worker");
  for (const session of assignable.sort((a, b) => Number(a.worker) - Number(b.worker) || compare(a.name, b.name))) {
    add(session.name, `${session.worker ? "Worker" : "Agent"} · ${session.name}`);
  }
  const named = new Set(board.columns.flatMap((column) => column.cards.map((card) => card.assignee)));
  for (const name of [...named].sort(compare)) add(name, name);
  return choices;
}

/** Ordinal (code unit) order. */
function compare(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

/** Board name, `(archived)`, and the ID when another board shares the name. */
export function boardLabel(boards: readonly ProjectBoard[], board: ProjectBoard): string {
  const name = board.name + (board.archived ? " (archived)" : "");
  return boards.filter((other) => other.name === board.name).length > 1 ? `${name} · ${board.id}` : name;
}

/** The search matches key, former keys, title and description; `null` assignee is anyone. */
/** The pane's board, else this device's last pick, else the first; a board that has gone falls through. */
export function shownBoard(
  boards: readonly ProjectBoard[],
  pane: string | undefined,
  remembered: string | undefined,
): ProjectBoard | undefined {
  return boards.find((each) => each.id === pane) ?? boards.find((each) => each.id === remembered) ?? boards[0];
}

export function cardMatches(card: BoardCard, search: string, assignee: string | null): boolean {
  if (assignee !== null && card.assignee !== assignee) return false;
  const query = search.trim().toLowerCase();
  if (!query) return true;
  return [card.key, ...card.previousKeys, card.title, card.description, ...card.labels].some((text) =>
    text.toLowerCase().includes(query),
  );
}

/** Priorities the daemon accepts, lowest first; empty is none. */
export const PRIORITIES: readonly Choice[] = [
  { value: "", label: "No priority" },
  { value: "low", label: "Low" },
  { value: "medium", label: "Medium" },
  { value: "high", label: "High" },
  { value: "urgent", label: "Urgent" },
];

export function priorityLabel(priority: string): string {
  return PRIORITIES.find((choice) => choice.value === priority)?.label ?? priority;
}

/** A stable hue per label, so a label keeps its color on every card and board. */
export function labelHue(label: string): number {
  let hash = 0;
  for (const char of label.toLowerCase()) hash = (hash * 31 + char.codePointAt(0)!) >>> 0;
  return hash % 360;
}

/** Labels used elsewhere on the board, not on this card, that contain the query. */
export function labelSuggestions(board: ProjectBoard, card: BoardCard, query: string): string[] {
  const own = new Set(card.labels.map((label) => label.toLowerCase()));
  const needle = query.trim().toLowerCase();
  const found = new Map<string, string>();
  for (const label of board.columns.flatMap((column) => column.cards.flatMap((each) => each.labels))) {
    const key = label.toLowerCase();
    if (!own.has(key) && key.includes(needle) && !found.has(key)) found.set(key, label);
  }
  return [...found.values()].sort((a, b) => a.localeCompare(b, undefined, { sensitivity: "base" }));
}

export function checklistProgress(card: BoardCard): { done: number; total: number } {
  return { done: card.checklist.filter((item) => item.done).length, total: card.checklist.length };
}

/** A move waiting on the daemon. `before` is the card or column it lands before; empty appends. */
export type PendingMove =
  /** `cards`: the dragged card, or a whole selection in board order; they land together. */
  | { readonly kind: "card"; readonly cards: readonly string[]; readonly column: string; readonly before: string }
  | { readonly kind: "column"; readonly column: string; readonly before: string };

/** The columns to draw: the pending move applied, then the filters. */
export function boardColumns(
  board: ProjectBoard,
  search: string,
  assignee: string | null,
  pending: PendingMove | null,
): ColumnView[] {
  let columns = board.columns.map((column) => ({
    id: column.id,
    name: column.name,
    role: column.role,
    cards: [...column.cards],
  }));
  if (pending?.kind === "column") {
    const moved = columns.find((column) => column.id === pending.column);
    if (moved) {
      columns = columns.filter((column) => column !== moved);
      const at = pending.before ? columns.findIndex((column) => column.id === pending.before) : -1;
      columns.splice(at < 0 ? columns.length : at, 0, moved);
    }
  } else if (pending?.kind === "card") {
    const target = columns.find((column) => column.id === pending.column);
    const all = columns.flatMap((column) => column.cards);
    const moving = pending.cards.flatMap((id) => all.filter((card) => card.id === id));
    if (target && moving.length) {
      for (const column of columns) column.cards = column.cards.filter((card) => !moving.includes(card));
      const at = pending.before ? target.cards.findIndex((each) => each.id === pending.before) : -1;
      target.cards.splice(at < 0 ? target.cards.length : at, 0, ...moving);
    }
  }
  return columns.map((column) => ({
    ...column,
    total: column.cards.length,
    cards: column.cards.filter((card) => cardMatches(card, search, assignee)),
  }));
}

/** A drop back where the item started changes nothing; the daemon would still log it. */
export function moveChangesNothing(columns: readonly ColumnView[], move: PendingMove): boolean {
  if (move.kind === "column") {
    const index = columns.findIndex((column) => column.id === move.column);
    return (columns[index + 1]?.id ?? "") === move.before;
  }
  // A group already in place may still be scattered; only a lone card is checked.
  if (move.cards.length !== 1) return false;
  const [id] = move.cards;
  const column = columns.find((each) => each.cards.some((card) => card.id === id));
  if (!column || column.id !== move.column) return false;
  const index = column.cards.findIndex((card) => card.id === id);
  return (column.cards[index + 1]?.id ?? "") === move.before;
}

/** An archived card with the column it left. */
export interface ArchivedCard {
  readonly column: string;
  readonly card: BoardCard;
}

/** A board's archived cards that pass the filters, most recently archived first. */
export function archivedCards(board: ProjectBoard, search: string, assignee: string | null): ArchivedCard[] {
  return board.columns
    .flatMap((column) => column.archivedCards.map((card) => ({ column: column.name, card })))
    .filter(({ card }) => cardMatches(card, search, assignee))
    .sort((a, b) => Number(b.card.archivedMs - a.card.archivedMs));
}

/** The given card IDs that are on `board`, in board order. */
export function inBoardOrder(board: ProjectBoard, ids: ReadonlySet<string>): string[] {
  return board.columns.flatMap((column) => column.cards.flatMap((card) => (ids.has(card.id) ? [card.id] : [])));
}

/** A card by ID on the boards, or among the archived cards the catalog carries. */
export function findCard(boards: readonly ProjectBoard[], id: string): CardRef | undefined {
  for (const board of boards) {
    for (const column of board.columns) {
      const card = column.cards.find((each) => each.id === id) ?? column.archivedCards.find((each) => each.id === id);
      if (card) return { board, card };
    }
  }
  return undefined;
}

/** Every card on every board; with `archived`, the archived cards the catalog carries too. */
function allCards(boards: readonly ProjectBoard[], archived = false): CardRef[] {
  return boards.flatMap((board) =>
    board.columns.flatMap((column) =>
      [...column.cards, ...(archived ? column.archivedCards : [])].map((card) => ({ board, card })),
    ),
  );
}

/**
 * A card link target: links store card IDs; a typed key, or a key the card had before
 * its board was re-keyed, resolves when it is unique, or to the card on the owner's
 * board. Archived cards resolve too, so their links keep their labels.
 */
export function resolveCard(
  boards: readonly ProjectBoard[],
  owner: ProjectBoard | undefined,
  target: string,
): CardRef | undefined {
  const cards = allCards(boards, true);
  const exact = cards.find(({ card }) => card.id === target);
  if (exact) return exact;
  const key = target.toLowerCase();
  const pick = (matches: CardRef[]) =>
    matches.length === 1 ? matches[0] : matches.find(({ board }) => board.id === owner?.id);
  return (
    pick(cards.filter(({ card }) => card.key.toLowerCase() === key)) ??
    pick(cards.filter(({ card }) => card.previousKeys.some((previous) => previous.toLowerCase() === key)))
  );
}

/** A checkout a worktree link may name. Links store its ID. */
export interface WorktreeTarget {
  readonly id: string;
  readonly project: string;
  readonly label: string;
}

export interface LinkContext {
  readonly boards: readonly ProjectBoard[];
  readonly board: ProjectBoard;
  readonly tasks: readonly Task[];
  readonly worktrees: readonly WorktreeTarget[];
}

/** The worktree a link names, when it is a known linked worktree that Land can act on. */
export function landableWorktree(link: BoardLink, context: LinkContext): WorktreeTarget | undefined {
  if (link.kind !== "worktree" || link.target === "main") return undefined;
  return context.worktrees.find((tree) => tree.id === link.target && tree.id !== "main");
}

/** How a link reads on the card: card key and title, worktree label, task summary. */
export function linkLabel(link: BoardLink, context: LinkContext): string {
  if (link.kind === "card") {
    const destination = resolveCard(context.boards, context.board, link.target)?.card;
    if (destination) {
      const archived = Number(destination.archivedMs) ? " (archived)" : "";
      return `${destination.key} · ${destination.title}${archived}`;
    }
  }
  if (link.kind === "worktree") {
    return context.worktrees.find((tree) => tree.id === link.target)?.label ?? link.target;
  }
  if (link.kind === "task") {
    const task = context.tasks.find((each) => each.id === link.target);
    if (task) return `${taskSummary(task)} · ${taskStatus(task.status)}`;
  }
  return link.target;
}

/** Kinds for the link editor: the standard ones, then kinds other cards use. */
export function linkKinds(board: ProjectBoard): string[] {
  const used = board.columns.flatMap((column) => column.cards.flatMap((card) => card.links.map((link) => link.kind)));
  return [...new Set([...LINK_KINDS, ...used])];
}

/**
 * What a typed link target saves as: a resolved card's ID, a picked worktree's ID, or the
 * text, which the daemon resolves the same way (a worktree by ID, name or path).
 */
export function storedTarget(kind: string, typed: string, context: LinkContext, picked?: WorktreeTarget): string {
  const target = typed.trim();
  if (kind === "card") return resolveCard(context.boards, context.board, target)?.card.id ?? target;
  if (kind === "worktree" && picked && picked.label === target) return picked.id;
  return target;
}

/** Whether the editor can save the link: non-empty, a real other card for `card`, not linked yet. */
export function linkReady(
  kind: string,
  typed: string,
  card: BoardCard,
  context: LinkContext,
  picked?: WorktreeTarget,
): boolean {
  const target = typed.trim();
  if (!target) return false;
  if (kind === "card") {
    const destination = resolveCard(context.boards, context.board, target);
    if (!destination || destination.card.id === card.id) return false;
  }
  const stored = storedTarget(kind, typed, context, picked);
  return !card.links.some((link) => link.kind === kind && link.target === stored);
}

/** Up to six suggestions matching the typed text, without links the card already has. */
export function linkSuggestions(kind: string, typed: string, card: BoardCard, context: LinkContext): Choice[] {
  const target = typed.trim().toLowerCase();
  const sameKind = context.board.columns
    .flatMap((column) => column.cards.flatMap((each) => each.links))
    .filter((link) => link.kind === kind)
    .map((link) => ({ value: link.target, label: link.target }));
  let candidates: Choice[];
  if (kind === "card") {
    candidates = allCards(context.boards)
      .filter((each) => each.card.id !== card.id)
      .map((each) => ({ value: each.card.id, label: `${each.card.key} · ${each.card.title} · ${each.board.name}` }));
  } else if (kind === "task") {
    candidates = [
      ...context.tasks.map((task) => ({ value: task.id, label: `${taskSummary(task)} · ${task.id}` })),
      ...sameKind,
    ];
  } else if (kind === "worktree") {
    candidates = [
      ...context.worktrees.map((tree) => ({ value: tree.id, label: `${tree.project} / ${tree.label}` })),
      ...sameKind,
    ];
  } else {
    candidates = sameKind;
  }
  const seen = new Set<string>();
  const result: Choice[] = [];
  for (const choice of candidates) {
    if (!choice.value || seen.has(choice.value)) continue;
    if (target && !choice.label.toLowerCase().includes(target) && !choice.value.toLowerCase().includes(target))
      continue;
    if (card.links.some((link) => link.kind === kind && link.target === choice.value)) continue;
    seen.add(choice.value);
    result.push(choice);
    if (result.length === 6) break;
  }
  return result;
}

/** What the link field shows for a picked suggestion: a card's key when it resolves back uniquely. */
export function suggestionText(kind: string, choice: Choice, context: LinkContext): string {
  if (kind === "card") {
    const picked = resolveCard(context.boards, context.board, choice.value)?.card;
    if (picked && resolveCard(context.boards, context.board, picked.key)?.card.id === picked.id) return picked.key;
  }
  if (kind === "worktree") {
    const tree = context.worktrees.find((each) => each.id === choice.value);
    if (tree) return tree.label;
  }
  return choice.value;
}

/** Initials for an assignee avatar: `You` for the host, else up to two letters. */
export function initials(name: string): string {
  if (name === HOST) return "You";
  const parts = name.split(/[^\p{L}\p{N}]+/u).filter(Boolean);
  const letters = parts.length > 1 ? parts[0]![0]! + parts[1]![0]! : (parts[0] ?? name).slice(0, 2);
  return letters.toUpperCase();
}

/** A pasted title on one line; the daemon refuses line breaks and tabs in names. */
export function oneLine(text: string): string {
  return text.replace(/\s+/g, " ").trim();
}
