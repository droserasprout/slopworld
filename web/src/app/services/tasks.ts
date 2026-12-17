//! Task mailbox queries and operations, plus the mailbox semantics of one record.
//! Task records have no socket update event, so the feed polls every ten seconds
//! while a reader holds it, with the list's revision so an unchanged list is not resent.
//! The feed holds list rows: each body on one line and cut, without the note or history.
//! Views that show a task's text read it whole with `whole`, which shares one read
//! per task and change (its `updatedMs`) among every view showing it.

import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import { documentVisibility, visiblePoll } from "../../platform/pageVisibility";
import type { Task, TaskBatchResult } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
import { requireConnection } from "./connection";

/** The daemon's name for the operator. */
export const HOST = "host";

/** `checking`: the finish gate runs the project checks on the recipient's finish. */
export const TASK_STATUSES = ["queued", "accepted", "working", "checking", "done", "failed", "canceled"] as const;
export type TaskStatus = (typeof TASK_STATUSES)[number];
/** The statuses the host may set on an incoming task. */
export const SETTABLE_STATUSES: readonly TaskStatus[] = ["accepted", "working", "done", "failed"];

/** Unknown wire values read as queued. */
export function taskStatus(value: string | undefined): TaskStatus {
  const status = (value ?? "").toLowerCase();
  return (TASK_STATUSES as readonly string[]).includes(status) ? (status as TaskStatus) : "queued";
}

/** What the finish gate did with the task, for the reader's status line; empty without a gate. */
export function taskGateLabel(task: Pick<Task, "status" | "gate">): string {
  const gate = task.gate;
  if (!gate) return "";
  if (gate.skipped) return `checks skipped: ${gate.skipped}`;
  const failed = gate.attempts === 1 ? "1 failed round" : `${gate.attempts} failed rounds`;
  if (taskStatus(task.status) === "checking") {
    return gate.attempts ? `checks running, after ${failed}` : "checks running";
  }
  return gate.attempts ? `checks: ${failed}` : "";
}

export function taskIsClosed(task: Task): boolean {
  return ["done", "failed", "canceled"].includes(taskStatus(task.status));
}

export const taskIncoming = (task: Task): boolean => task.to === HOST;
export const taskOutgoing = (task: Task): boolean => task.from === HOST;
export const taskIsWorker = (task: Task): boolean => !!task.worker?.session;
/** The other party from the host's side: the sender of incoming work, else the recipient. */
export const taskCounterpart = (task: Task): string => (taskIncoming(task) ? task.from : task.to);

/** The host may cancel any unfinished task. */
export function taskCanCancel(task: Task): boolean {
  return !taskIsClosed(task);
}

export function taskDirection(task: Task): string {
  return taskIncoming(task)
    ? `${task.from} -> you`
    : taskOutgoing(task)
      ? `you -> ${task.to}`
      : `${task.from} -> ${task.to}`;
}

/** Collapse whitespace runs to single spaces and trim. */
export function oneLine(text: string | undefined): string {
  return (text ?? "").split(/\s+/u).filter(Boolean).join(" ");
}

/** Row text: the body on one line, cut at 160 characters. */
const SUMMARY_CHARS = 160;
export function taskSummary(task: Task): string {
  const one = oneLine(task.body);
  if (one.length <= SUMMARY_CHARS) return one;
  let end = SUMMARY_CHARS;
  // Keep both halves of a surrogate pair together.
  if (/[\uD800-\uDBFF]/u.test(one[end - 1] ?? "") && /[\uDC00-\uDFFF]/u.test(one[end] ?? "")) end--;
  return `${one.slice(0, end).trimEnd()}...`;
}

/** Compact age: now, 12s, 5m, 3h, 2d. */
export function compactAge(thenMs: bigint | number, nowMs = Date.now()): string {
  const seconds = Math.floor((nowMs - Number(thenMs)) / 1000);
  if (seconds <= 0) return "now";
  if (seconds < 60) return `${seconds}s`;
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m`;
  if (seconds < 86400) return `${Math.floor(seconds / 3600)}h`;
  return `${Math.floor(seconds / 86400)}d`;
}

/** Palette row text. */
export function taskLabel(task: Task): string {
  return `${taskSummary(task)}  (${taskStatus(task.status)}, ${taskDirection(task)})  -  ${task.id}`;
}

/** A partial batch as one message; null when all went through. */
export function batchError(result: TaskBatchResult): string | null {
  if (!result.failed.length && !result.unattempted.length) return null;
  const details = result.failed.map(({ id, error }) => `${id}: ${error}`).join("; ");
  return `Changed ${result.committed.length} tasks; failed ${result.failed.length}; not attempted ${result.unattempted.length}. ${details}`;
}

interface WholeTask {
  task?: Task;
  pending?: { readonly updatedMs: bigint; readonly read: Promise<Task | undefined> };
}

export class Tasks {
  readonly feed: Resource<Task[]>;

  #readers = 0;
  #stopPoll: (() => void) | undefined;
  /** The daemon revision of each list read, so a value only ever pairs with its own. */
  readonly #revisions = new WeakMap<Task[], string>();
  /** Whole tasks by ID, each with the read in flight for a newer row. */
  readonly #whole = new Map<string, WholeTask>();

  constructor(readonly hub: Hub) {
    this.feed = new Resource(hub, {
      load: async (hub) => {
        const held = this.feed.value.get();
        const since = held ? this.#revisions.get(held) : undefined;
        // The host UI is the operator's task board, so it lists agent-to-agent work too.
        const reply = await hub.call("tasks", "GET", { query: { all: true, summary: true, since }, caller: HOST });
        if (reply.unchanged && held) return held;
        const tasks = reply.tasks.sort((a, b) =>
          a.updatedMs > b.updatedMs ? -1 : a.updatedMs < b.updatedMs ? 1 : a.id.localeCompare(b.id),
        );
        if (reply.revision) this.#revisions.set(tasks, reply.revision);
        this.#forgetWhole(tasks);
        return tasks;
      },
    });
  }

  retain(): () => void {
    const release = this.feed.retain();
    if (this.#readers++ === 0) {
      this.#stopPoll = visiblePoll(this.hub.page ?? documentVisibility, 10_000, () => {
        if (!this.feed.loading.get()) void this.feed.refresh();
      });
    }
    let released = false;
    return () => {
      if (released) return;
      released = true;
      release();
      if (--this.#readers === 0) this.#stopPoll?.();
    };
  }

  find(id: string): Task | undefined {
    return this.feed.value.get()?.find((task) => task.id === id);
  }

  /** The daemon revision a feed value was read at, if it reported one. */
  revisionOf(tasks: Task[] | null | undefined): string | undefined {
    return tasks ? this.#revisions.get(tasks) : undefined;
  }

  /**
   * The task of a feed row whole: body, note and history. Reads it only when no
   * held or pending read is at least as new as the row, so views showing the same
   * task share one read per change. A failed read keeps the last whole task.
   */
  async whole(row: Task): Promise<Task | undefined> {
    const entry = this.#whole.get(row.id) ?? {};
    this.#whole.set(row.id, entry);
    if (entry.task && entry.task.updatedMs >= row.updatedMs) return entry.task;
    if (entry.pending && entry.pending.updatedMs >= row.updatedMs) return entry.pending.read;
    const read = this.hub
      .call("task", "GET", { params: { id: row.id }, caller: HOST })
      .then(({ task }) => {
        // A newer read may have landed first; never step back.
        if (task && (!entry.task || task.updatedMs >= entry.task.updatedMs)) entry.task = task;
        return entry.task;
      })
      .catch(() => entry.task)
      .finally(() => {
        if (entry.pending?.read === read) entry.pending = undefined;
      });
    entry.pending = { updatedMs: row.updatedMs, read };
    return read;
  }

  /** Drop whole tasks the list no longer holds. */
  #forgetWhole(rows: readonly Task[]): void {
    const listed = new Set(rows.map((row) => row.id));
    for (const id of this.#whole.keys()) if (!listed.has(id)) this.#whole.delete(id);
  }

  spawn(body: RequestOf<"workers", "POST">, caller = HOST) {
    return this.#change(() => this.hub.call("workers", "POST", { body, caller }));
  }

  async update(id: string, status: string, note: string): Promise<void> {
    await this.#change(() => this.hub.call("task", "POST", { params: { id }, body: { status, note }, caller: HOST }));
  }

  async cancel(id: string): Promise<void> {
    await this.cancelMany([id]);
  }

  /** Cancel for both participants; throws the batch summary when any task stayed. */
  async cancelMany(ids: readonly string[]): Promise<void> {
    const result = await this.#change(() =>
      this.hub.call("tasksCancel", "POST", { body: { ids: [...ids] }, caller: HOST }),
    );
    const error = batchError(result);
    if (error) throw new Error(error);
  }

  async remove(id: string): Promise<void> {
    await this.removeMany([id]);
  }

  /** Remove from both participants' lists; throws the batch summary when any task stayed. */
  async removeMany(ids: readonly string[]): Promise<void> {
    const result = await this.#change(() =>
      this.hub.call("tasksRemove", "POST", { body: { ids: [...ids] }, caller: HOST }),
    );
    const error = batchError(result);
    if (error) throw new Error(error);
  }

  async #change<T>(call: () => Promise<T>): Promise<T> {
    const generation = requireConnection(this.hub);
    let reply: T;
    try {
      reply = await call();
    } finally {
      // A worker launch failure may leave a task with a recorded failure result.
      if (this.hub.generation === generation) await this.feed.refresh();
    }
    requireConnection(this.hub, generation);
    return reply;
  }
}
