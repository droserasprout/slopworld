//! Durable session mutations and terminal handoffs against the authoritative catalog.

import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import type { SessionConfig, SessionView, StoredState } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
import { requireConnection } from "./connection";

export type SessionDraft = Exclude<RequestOf<"sessions", "POST">, SessionConfig>;
export type SessionAction = "start" | "stop" | "restart" | "resume";

export type AgentState = "down" | "idle" | "working";

export function visibleAgentState(session: SessionView): AgentState {
  if (!session.runtime?.alive) return "down";
  return session.runtime.state === "working" ? "working" : "idle";
}

const actionRoutes = {
  start: "sessionStart",
  stop: "sessionStop",
  restart: "sessionRestart",
  resume: "sessionResume",
} as const;

export class Sessions {
  readonly catalog: Resource<SessionView[]>;
  readonly storage: Resource<StoredState[]>;
  readonly #editing = new Set<string>();

  constructor(readonly hub: Hub) {
    // Launch handoffs wait for an authoritative read, so a push only triggers one.
    // The connect snapshot's push is that read's trigger; no separate connect read.
    this.catalog = new Resource<SessionView[]>(hub, {
      load: async (hub) => (await hub.call("sessions", "GET")).sessions,
      refreshOn: ["sessions"],
      snapshot: true,
    });
    this.storage = new Resource<StoredState[]>(hub, {
      load: async (hub) => (await hub.call("state", "GET", { query: { sizes: false } })).entries,
    });
    this.catalog.retain();
  }

  async loadDraft(session: SessionView): Promise<SessionDraft> {
    const generation = requireConnection(this.hub);
    const reply = await this.hub.call("config", "GET");
    requireConnection(this.hub, generation);
    const current = this.catalog.value.get()?.find(({ name }) => name === session.name);
    if (!current || current.launch?.stateId !== session.launch?.stateId) {
      throw new Error("The session changed while its settings were loading.");
    }
    const saved = reply.values?.session.find(({ name }) => name === session.name);
    if (!saved || (session.launch?.stateId && saved.stateId !== session.launch.stateId)) {
      throw new Error("The saved agent record is no longer available.");
    }
    const { $typeName: _typeName, ...draft } = saved;
    return draft;
  }

  async create(body: SessionDraft, template?: string): Promise<SessionView> {
    const generation = requireConnection(this.hub);
    const name = body.name ?? "";
    return this.#edit([name], async () => {
      if (template) {
        await this.hub.call("templateCreate", "POST", {
          params: { name: template },
          body: { name, project: body.project, overrides: body },
        });
      } else {
        await this.hub.call("sessions", "POST", { body });
      }
      return this.#awaitSession(generation, name);
    });
  }

  async update(source: SessionView, body: SessionDraft, handoff: (name: string) => void): Promise<void> {
    const generation = requireConnection(this.hub);
    const name = body.name ?? source.name;
    await this.#edit([source.name, name], async () => {
      this.#assertIdentity(source);
      await this.hub.call("sessionUpdate", "PUT", { params: { name: source.name }, body });
      if (name === source.name) {
        await this.catalog.refresh();
        requireConnection(this.hub, generation);
        return;
      }
      await this.#awaitSession(generation, name, (entry) =>
        !source.launch?.stateId || entry.launch?.stateId === source.launch.stateId,
      );
      requireConnection(this.hub, generation);
      handoff(name);
    });
  }

  async action(session: SessionView, action: SessionAction): Promise<SessionView | undefined> {
    const generation = requireConnection(this.hub);
    return this.#edit([session.name], async () => {
      this.#assertIdentity(session, true);
      await this.hub.call(actionRoutes[action], "POST", { params: { name: session.name } });
      if (action !== "stop") {
        return this.#awaitSession(generation, session.name, (entry) =>
          entry.runtime?.alive === true &&
          entry.launch?.stateId === session.launch?.stateId &&
          (!session.runtime?.alive || entry.runtime.runId !== session.runtime.runId),
        );
      }
      await this.catalog.refresh();
      requireConnection(this.hub, generation);
    });
  }

  async label(session: SessionView, label: string): Promise<void> {
    await this.#change(session, () =>
      this.hub.call("sessionLabel", "PUT", { params: { name: session.name }, body: { label } }),
    );
  }

  async remove(session: SessionView): Promise<void> {
    await this.#change(session, () =>
      this.hub.call("session", "DELETE", { params: { name: session.name } }),
    );
    await this.storage.refresh();
  }

  async resetState(session: SessionView): Promise<void> {
    await this.#change(session, () =>
      this.hub.call("sessionStateReset", "POST", { params: { name: session.name } }),
    );
    void this.storage.refresh();
  }

  async savePermissions(session: SessionView, body: RequestOf<"agentPermissions", "PUT">): Promise<void> {
    await this.#change(session, () =>
      this.hub.call("agentPermissions", "PUT", { params: { name: session.name }, body }),
    );
  }

  async shell(project: string, worktree: string): Promise<SessionView> {
    const generation = requireConnection(this.hub);
    const { session } = await this.hub.call("run", "POST", {
      body: { kind: "shell", host: true, project, worktree },
    });
    return this.#awaitSession(generation, session, (entry) => entry.host && entry.runtime?.alive === true);
  }

  async waitForWorker(generation: number, name: string, taskId: string): Promise<SessionView> {
    return this.#awaitSession(generation, name, (entry) => entry.worker?.taskId === taskId);
  }

  async restore(key: string): Promise<SessionView> {
    const generation = requireConnection(this.hub);
    return this.#edit([key], async () => {
      const { session } = await this.hub.call("stateTrashRestore", "POST", { params: { key } });
      requireConnection(this.hub, generation);
      void this.storage.refresh();
      return this.#awaitSession(generation, session);
    });
  }

  async purge(key: string): Promise<void> {
    const generation = requireConnection(this.hub);
    await this.#edit([key], async () => {
      await this.hub.call("stateItem", "DELETE", { params: { kind: "trash", key } });
      requireConnection(this.hub, generation);
      await this.storage.refresh();
    });
  }

  async #change(session: SessionView, call: () => Promise<unknown>): Promise<void> {
    const generation = requireConnection(this.hub);
    await this.#edit([session.name], async () => {
      this.#assertIdentity(session);
      await call();
      requireConnection(this.hub, generation);
      await this.catalog.refresh();
      requireConnection(this.hub, generation);
    });
  }

  #assertIdentity(session: SessionView, matchRun = false): void {
    const current = this.catalog.value.get()?.find(({ name }) => name === session.name);
    if (!current || current.launch?.stateId !== session.launch?.stateId ||
        (matchRun && current.runtime?.runId !== session.runtime?.runId)) {
      throw new Error("The session has changed. Select it again to retry.");
    }
  }

  async #edit<T>(names: string[], work: () => Promise<T>): Promise<T> {
    if (names.some((name) => this.#editing.has(name))) {
      throw new Error("Another operation is still running for this session.");
    }
    for (const name of names) this.#editing.add(name);
    try {
      return await work();
    } finally {
      for (const name of names) this.#editing.delete(name);
    }
  }

  /** A launch acknowledgement may precede the catalog entry. Require a read
   * started after the acknowledgement, then follow subsequent invalidations. */
  #awaitSession(
    generation: number,
    name: string,
    accept: (entry: SessionView) => boolean = () => true,
  ): Promise<SessionView> {
    requireConnection(this.hub, generation);
    if (!name) throw new Error("The daemon did not return a session name.");
    return new Promise((resolve, reject) => {
      const check = () => {
        if (this.hub.generation !== generation) {
          finish();
          reject(new Error("Connection changed before the session could be opened. Check the Agents sidebar."));
          return;
        }
        const entry = this.catalog.value.get()?.find((session) => session.name === name && accept(session));
        if (entry) {
          finish();
          resolve(entry);
        }
      };
      const finish = () => {
        offStatus();
        offCatalog();
        this.hub.clock.clearTimeout(timer);
      };
      const offStatus = this.hub.status.subscribe(() => {
        if (this.hub.generation !== generation) check();
      });
      const offCatalog = this.catalog.value.subscribe(check);
      const timer = this.hub.clock.setTimeout(() => {
        finish();
        reject(new Error(this.catalog.error.get() ?? `The daemon accepted the request, but ${name} has not appeared in the catalog.`));
      }, 10_000);
      void this.catalog.refresh();
    });
  }
}
