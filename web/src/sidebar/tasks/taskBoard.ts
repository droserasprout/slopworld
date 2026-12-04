//! Task board model without rendering: filters, visible rows with their counts, and
//! row selection (mod `FilterSelection`, `TaskFilters`, `TaskBoardRows`,
//! `TasksView.Selection`). `TasksTab.tsx` draws it and owns the menus.

import type { Task } from "../../protocol/gen/slopworld_pb";
import { HOST, TASK_STATUSES, taskIncoming, taskIsClosed, taskOutgoing, taskStatus, type TaskStatus } from "../../app/services/tasks";

/** A multi-choice filter that starts with everything selected (`FilterSelection`). */
export class FilterSelection<T> {
  #selected = new Set<T>();
  #all = true;

  get allSelected(): boolean {
    return this.#all;
  }

  contains(value: T): boolean {
    return this.#all || this.#selected.has(value);
  }

  selectAll(): void {
    this.#selected.clear();
    this.#all = true;
  }

  deselectAll(): void {
    this.#selected.clear();
    this.#all = false;
  }

  toggleAll(): void {
    if (this.#all) this.deselectAll();
    else this.selectAll();
  }

  /** Unticking one value from "all" keeps every other listed value. */
  toggle(value: T, values: Iterable<T>): void {
    if (this.#all) {
      for (const each of values) this.#selected.add(each);
      this.#all = false;
    }
    if (!this.#selected.delete(value)) this.#selected.add(value);
  }
}

export type TaskDirection = "incoming" | "outgoing" | "peer";
export const TASK_DIRECTIONS: readonly TaskDirection[] = ["incoming", "outgoing", "peer"];
export const DIRECTION_LABELS: Record<TaskDirection, string> = {
  incoming: "Incoming to you",
  outgoing: "Sent by you",
  peer: "Between agents",
};

export class TaskFilters {
  readonly status = new FilterSelection<TaskStatus>();
  readonly direction = new FilterSelection<TaskDirection>();
  readonly agent = new FilterSelection<string>();

  get filtering(): boolean {
    return !this.status.allSelected || !this.direction.allSelected || !this.agent.allSelected;
  }

  matches(task: Task): boolean {
    if (!this.status.contains(taskStatus(task.status))) return false;
    const incoming = taskIncoming(task);
    const outgoing = taskOutgoing(task);
    const direction = (incoming && this.direction.contains("incoming"))
      || (outgoing && this.direction.contains("outgoing"))
      || (!incoming && !outgoing && this.direction.contains("peer"));
    return direction && (this.agent.allSelected
      || (task.from !== HOST && this.agent.contains(task.from))
      || (task.to !== HOST && this.agent.contains(task.to)));
  }

  clear(): void {
    this.status.selectAll();
    this.direction.selectAll();
    this.agent.selectAll();
  }

  /** "All tasks": clear when filtering, otherwise untick everything. */
  toggleAll(): void {
    if (this.filtering) this.clear();
    else {
      this.status.deselectAll();
      this.direction.deselectAll();
      this.agent.deselectAll();
    }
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

/** `12 tasks  ·  1 incoming  ·  3 sent  ·  2 between agents  ·  2 selected` (`TasksView.DrawHeader`). */
export function headerText(rows: TaskRows, total: number, filtering: boolean, selected: number): string {
  const count = filtering ? `${rows.visible.length} of ${total}` : String(total);
  return `${count} tasks  ·  ${rows.incoming} incoming  ·  ${rows.outgoing} sent`
    + (rows.peer > 0 ? `  ·  ${rows.peer} between agents` : "")
    + (selected > 0 ? `  ·  ${selected} selected` : "");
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
  readonly ids = new Set<string>();
  anchor: string | null = null;

  has(task: Task): boolean {
    return !!task.id && this.ids.has(task.id);
  }

  only(task: Task): void {
    this.ids.clear();
    if (task.id) this.ids.add(task.id);
    this.anchor = task.id || null;
  }

  toggle(task: Task): void {
    if (!task.id) return;
    if (!this.ids.delete(task.id)) this.ids.add(task.id);
    this.anchor = task.id;
  }

  /** Shift selects anchor..task among visible rows; Ctrl+Shift adds the range. */
  range(task: Task, visible: readonly Task[], extend: boolean): void {
    const anchor = visible.findIndex(({ id }) => id === this.anchor);
    const current = visible.findIndex(({ id }) => id === task.id);
    if (anchor < 0 || current < 0) {
      this.only(task);
      return;
    }
    if (!extend) this.ids.clear();
    for (let i = Math.min(anchor, current); i <= Math.max(anchor, current); i++) {
      const id = visible[i]!.id;
      if (id) this.ids.add(id);
    }
  }

  /** The selection a row menu acts on: every selected task when the row is one of them. */
  for(task: Task, all: readonly Task[]): Task[] {
    const selected = all.filter((each) => this.has(each));
    return selected.some(({ id }) => id === task.id) ? selected : [task];
  }

  prune(all: readonly Task[]): void {
    const live = new Set(all.map(({ id }) => id));
    for (const id of this.ids) if (!live.has(id)) this.ids.delete(id);
    if (this.anchor !== null && !live.has(this.anchor)) this.anchor = null;
  }
}
