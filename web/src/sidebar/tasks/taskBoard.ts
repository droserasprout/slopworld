//! Task board model without rendering: filters, visible rows with their counts, and
//! row selection. `TasksTab.tsx` draws it and owns the menus.

import type { Task } from "../../protocol/gen/slopworld_pb";
import { FilterSelection } from "../filterSelection";

export { FilterSelection };

import {
  HOST,
  TASK_STATUSES,
  type TaskStatus,
  taskIncoming,
  taskIsClosed,
  taskOutgoing,
  taskStatus,
} from "../../app/services/tasks";

export type TaskDirection = "incoming" | "outgoing" | "peer";
export const TASK_DIRECTIONS: readonly TaskDirection[] = ["incoming", "outgoing", "peer"];
export const DIRECTION_LABELS: Record<TaskDirection, string> = {
  incoming: "Incoming to you",
  outgoing: "Sent by you",
  peer: "Between agents",
};

/** The three task filters. Immutable: each change returns new filters. */
export class TaskFilters {
  constructor(
    readonly status = new FilterSelection<TaskStatus>(),
    readonly direction = new FilterSelection<TaskDirection>(),
    readonly agent = new FilterSelection<string>(),
  ) {}

  get filtering(): boolean {
    return !this.status.allSelected || !this.direction.allSelected || !this.agent.allSelected;
  }

  matches(task: Task): boolean {
    if (!this.status.contains(taskStatus(task.status))) return false;
    const incoming = taskIncoming(task);
    const outgoing = taskOutgoing(task);
    const direction =
      (incoming && this.direction.contains("incoming")) ||
      (outgoing && this.direction.contains("outgoing")) ||
      (!incoming && !outgoing && this.direction.contains("peer"));
    return (
      direction &&
      (this.agent.allSelected ||
        (task.from !== HOST && this.agent.contains(task.from)) ||
        (task.to !== HOST && this.agent.contains(task.to)))
    );
  }

  /** These filters with some of them replaced. */
  with(change: Partial<Pick<TaskFilters, "status" | "direction" | "agent">>): TaskFilters {
    return new TaskFilters(
      change.status ?? this.status,
      change.direction ?? this.direction,
      change.agent ?? this.agent,
    );
  }

  clear(): TaskFilters {
    return this.filtering ? new TaskFilters() : this;
  }

  /** "All tasks": clear when filtering, otherwise untick everything. */
  toggleAll(): TaskFilters {
    return this.filtering
      ? this.clear()
      : new TaskFilters(this.status.deselectAll(), this.direction.deselectAll(), this.agent.deselectAll());
  }
}

export { TASK_STATUSES };

export interface TaskRows {
  readonly visible: readonly Task[];
  /** Open (non-terminal) visible tasks by direction, for the header line. */
  readonly incoming: number;
  readonly outgoing: number;
  readonly peer: number;
}

export function taskRows(tasks: readonly Task[], filters: TaskFilters): TaskRows {
  const visible: Task[] = [];
  let incoming = 0;
  let outgoing = 0;
  let peer = 0;
  for (const task of tasks) {
    if (!filters.matches(task)) continue;
    visible.push(task);
    if (taskIsClosed(task)) continue;
    const into = taskIncoming(task);
    const out = taskOutgoing(task);
    if (into) incoming++;
    if (out) outgoing++;
    if (!into && !out) peer++;
  }
  return { visible, incoming, outgoing, peer };
}

/** `12 tasks  ·  1 incoming  ·  3 sent  ·  2 between agents  ·  2 selected`. */
export function headerText(rows: TaskRows, total: number, filtering: boolean, selected: number): string {
  const count = filtering ? `${rows.visible.length} of ${total}` : String(total);
  return (
    `${count} tasks  ·  ${rows.incoming} incoming  ·  ${rows.outgoing} sent` +
    (rows.peer > 0 ? `  ·  ${rows.peer} between agents` : "") +
    (selected > 0 ? `  ·  ${selected} selected` : "")
  );
}

/** Agent filter choices: every non-host session and task party, A–Z ignoring case. */
export function agentNames(sessions: readonly { name: string; host?: boolean }[], tasks: readonly Task[]): string[] {
  const names = new Set<string>();
  for (const session of sessions) if (!session.host && session.name) names.add(session.name);
  for (const task of tasks) {
    if (task.from !== HOST && task.from) names.add(task.from);
    if (task.to !== HOST && task.to) names.add(task.to);
  }
  return [...names].sort((a, b) => a.localeCompare(b, undefined, { sensitivity: "base" }));
}

/**
 * Row selection by task ID. Selection is pruned against every task, never the filter,
 * so a hidden selected task stays selected.
 */
export class TaskSelection {
  constructor(
    readonly ids: ReadonlySet<string> = new Set(),
    readonly anchor: string | null = null,
  ) {}

  has(task: Task): boolean {
    return !!task.id && this.ids.has(task.id);
  }

  only(task: Task): TaskSelection {
    return new TaskSelection(new Set(task.id ? [task.id] : []), task.id || null);
  }

  toggle(task: Task): TaskSelection {
    if (!task.id) return this;
    const ids = new Set(this.ids);
    if (!ids.delete(task.id)) ids.add(task.id);
    return new TaskSelection(ids, task.id);
  }

  /** The same tasks with `task` as the anchor for a following Shift-click. */
  anchoredAt(task: Task): TaskSelection {
    return new TaskSelection(this.ids, task.id);
  }

  /** Shift selects anchor..task among visible rows; Ctrl+Shift adds the range. */
  range(task: Task, visible: readonly Task[], extend: boolean): TaskSelection {
    const anchor = visible.findIndex(({ id }) => id === this.anchor);
    const current = visible.findIndex(({ id }) => id === task.id);
    if (anchor < 0 || current < 0) return this.only(task);
    const ids = new Set(extend ? this.ids : []);
    for (let i = Math.min(anchor, current); i <= Math.max(anchor, current); i++) {
      const id = visible[i]!.id;
      if (id) ids.add(id);
    }
    return new TaskSelection(ids, this.anchor);
  }

  /** The selection a row menu acts on: every selected task when the row is one of them. */
  for(task: Task, all: readonly Task[]): Task[] {
    const selected = all.filter((each) => this.has(each));
    return selected.some(({ id }) => id === task.id) ? selected : [task];
  }

  /** The selection without tasks that are gone; unchanged when every one is still there. */
  prune(all: readonly Task[]): TaskSelection {
    const live = new Set(all.map(({ id }) => id));
    const anchor = this.anchor !== null && !live.has(this.anchor) ? null : this.anchor;
    const ids = [...this.ids].filter((id) => live.has(id));
    return ids.length === this.ids.size && anchor === this.anchor ? this : new TaskSelection(new Set(ids), anchor);
  }
}
