//! Task mailbox queries and operations. Task records have no socket update event.

import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import type { Task } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
import { requireConnection } from "./connection";

export function taskIsClosed(task: Task): boolean {
  return ["done", "failed", "canceled"].includes(task.status);
}

export class Tasks {
  readonly feed: Resource<Task[]>;

  #readers = 0;
  #poll: ReturnType<typeof setInterval> | undefined;

  constructor(readonly hub: Hub) {
    this.feed = new Resource(hub, {
      load: async (hub) => (await hub.call("tasks", "GET", { query: { all: true } })).tasks.sort((a, b) =>
        a.updatedMs > b.updatedMs ? -1 : a.updatedMs < b.updatedMs ? 1 : a.id.localeCompare(b.id),
      ),
    });
  }

  retain(): () => void {
    const release = this.feed.retain();
    if (this.#readers++ === 0) {
      this.#poll = setInterval(() => {
        if (!this.feed.loading.get()) void this.feed.refresh();
      }, 10_000);
    }
    let released = false;
    return () => {
      if (released) return;
      released = true;
      release();
      if (--this.#readers === 0) clearInterval(this.#poll);
    };
  }

  async assign(to: string, body: string): Promise<void> {
    await this.#change(() => this.hub.call("tasks", "POST", { body: { to, body } }));
  }

  spawn(body: RequestOf<"workers", "POST">, caller?: string) {
    return this.#change(() => this.hub.call("workers", "POST", { body, caller }));
  }

  async update(id: string, status: string, note: string): Promise<void> {
    await this.#change(() => this.hub.call("task", "POST", { params: { id }, body: { status, note } }));
  }

  async followup(id: string, body: string): Promise<void> {
    await this.#change(() => this.hub.call("taskFollowup", "POST", { params: { id }, body: { body } }));
  }

  async cancel(id: string): Promise<void> {
    const result = await this.#change(() => this.hub.call("tasksCancel", "POST", { body: { ids: [id] } }));
    if (result.failed.length) throw new Error(result.failed[0]?.error);
  }

  async remove(id: string): Promise<void> {
    await this.#change(() => this.hub.call("task", "DELETE", { params: { id } }));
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
