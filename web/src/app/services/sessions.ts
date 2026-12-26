//! Durable session mutations and terminal handoffs. The hub owns the session catalog
//! (`hub.sessions`); this service reads it and asks for a fresh read only where a
//! handoff needs one started after its own request.

import type { Hub } from "../../hub/hub";
import type { SessionConfig, SessionView } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
import { requireConnection } from "./connection";

export type SessionDraft = Exclude<RequestOf<"sessionCreate", "POST">, SessionConfig>;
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

/** How long a change waits for earlier ones to the same session. */
const TURN_LIMIT_MS = 30_000;

export class Sessions {
  /** The operation each session name waits behind; it settles without a value or an error. */
  readonly #editing = new Map<string, Promise<void>>();

  constructor(readonly hub: Hub) {}

  list(): readonly SessionView[] {
    return this.hub.sessions.get();
  }

  find(name: string): SessionView | undefined {
    return this.list().find((session) => session.name === name);
  }

  busy(name: string): boolean {
    return this.#editing.has(name);
  }

  async loadDraft(session: SessionView): Promise<SessionDraft> {
    const generation = requireConnection(this.hub);
    const reply = await this.hub.call("config", "GET");
    requireConnection(this.hub, generation);
    const current = this.find(session.name);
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

  /**
   * Saves a new agent. The daemon starts one with autostart itself, so `started` says
   * whether the caller still has to.
   */
  async create(body: SessionDraft, template?: string): Promise<{ session: SessionView; started: boolean }> {
    const generation = requireConnection(this.hub);
    const name = body.name ?? "";
    return this.#edit(generation, [name], async () => {
      const taken = !!this.find(name);
      let created = name;
      try {
        if (template) {
          const reply = await this.hub.call("templateCreate", "POST", {
            params: { name: template },
            body: { name, project: body.project, overrides: body },
          });
          created = reply.session || name;
        } else await this.hub.call("sessionCreate", "POST", { body });
      } catch (error) {
        // An autostart agent is saved before it starts, and its failed start fails this request.
        if (!body.autostart || taken) throw error;
        await this.hub.refreshSessions(generation);
        requireConnection(this.hub, generation);
        const session = this.find(name);
        if (!session) throw error;
        return { session, started: false };
      }
      const session = await this.#awaitSession(generation, created);
      return { session, started: !!body.autostart || session.runtime?.alive === true };
    });
  }

  /** Resolves once the catalog lists the saved session under its new name. */
  async update(source: SessionView, body: SessionDraft): Promise<void> {
    const generation = requireConnection(this.hub);
    const name = body.name ?? source.name;
    await this.#edit(generation, [source.name, name], async () => {
      this.#assertIdentity(source);
      await this.hub.call("sessionUpdate", "PUT", { params: { name: source.name }, body });
      if (name === source.name) {
        await this.hub.refreshSessions(generation);
        requireConnection(this.hub, generation);
        return;
      }
      await this.#awaitSession(
        generation,
        name,
        (entry) => !source.launch?.stateId || entry.launch?.stateId === source.launch.stateId,
      );
      requireConnection(this.hub, generation);
    });
  }

  async action(session: SessionView, action: SessionAction): Promise<SessionView | undefined> {
    const generation = requireConnection(this.hub);
    this.#assertIdentity(session, true);
    return this.#edit(generation, [session.name], async () => {
      // An operation this one waited for may have replaced the run, so only the agent must match.
      const replaced = this.#assertIdentity(session).runtime;
      await this.hub.call(actionRoutes[action], "POST", { params: { name: session.name } });
      if (action === "resume") {
        return this.#awaitSession(
          generation,
          session.name,
          (entry) =>
            entry.runtime?.alive === true &&
            entry.launch?.stateId === session.launch?.stateId &&
            (!replaced?.alive || entry.runtime.runId !== replaced.runId),
        );
      }
      await this.hub.refreshSessions(generation);
      requireConnection(this.hub, generation);
    });
  }

  async label(session: SessionView, label: string): Promise<void> {
    await this.#change(session, () =>
      this.hub.call("sessionLabel", "PUT", { params: { name: session.name }, body: { label } }),
    );
  }

  async remove(session: SessionView): Promise<void> {
    await this.#change(session, () => this.hub.call("session", "DELETE", { params: { name: session.name } }));
  }

  async resetState(session: SessionView): Promise<void> {
    await this.#change(session, () => this.hub.call("sessionStateReset", "POST", { params: { name: session.name } }));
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

  async agentShell(source: SessionView): Promise<SessionView> {
    const generation = requireConnection(this.hub);
    this.#assertIdentity(source);
    const { session } = await this.hub.call("run", "POST", {
      body: { kind: "shell", project: source.project, like: source.name },
    });
    return this.#awaitSession(generation, session, (entry) => !entry.host && entry.runtime?.alive === true);
  }

  waitForSession(generation: number, name: string): Promise<SessionView> {
    return this.#awaitSession(generation, name);
  }

  async waitForWorker(generation: number, name: string, taskId: string): Promise<SessionView> {
    return this.#awaitSession(generation, name, (entry) => entry.worker?.taskId === taskId);
  }

  async #change(session: SessionView, call: () => Promise<unknown>): Promise<void> {
    const generation = requireConnection(this.hub);
    await this.#edit(generation, [session.name], async () => {
      this.#assertIdentity(session);
      await call();
      requireConnection(this.hub, generation);
      await this.hub.refreshSessions(generation);
      requireConnection(this.hub, generation);
    });
  }

  #assertIdentity(session: SessionView, matchRun = false): SessionView {
    const current = this.find(session.name);
    if (
      !current ||
      current.launch?.stateId !== session.launch?.stateId ||
      (matchRun && current.runtime?.runId !== session.runtime?.runId)
    ) {
      throw new Error("The session has changed. Select it again to retry.");
    }
    return current;
  }

  /**
   * Operations on one session run in the order they were asked for. The catalog often shows
   * an operation's result before its reply arrives, so the next one may be asked for already.
   */
  async #edit<T>(generation: number, names: string[], work: () => Promise<T>): Promise<T> {
    const before = names.flatMap((name) => this.#editing.get(name) ?? []);
    let finish!: () => void;
    const done = new Promise<void>((resolve) => {
      finish = resolve;
    });
    for (const name of names) this.#editing.set(name, done);
    const release = () => {
      // A later operation on the name may have taken its place.
      for (const name of names) if (this.#editing.get(name) === done) this.#editing.delete(name);
      finish();
    };
    if (before.length) {
      const earlier = Promise.all(before);
      try {
        await this.#turn(generation, earlier);
      } catch (error) {
        // Later operations still wait for the ones this one gave up on.
        void earlier.then(release);
        throw error;
      }
    }
    try {
      return await work();
    } finally {
      release();
    }
  }

  /** Waits for `earlier`, but not past the connection or `TURN_LIMIT_MS`: daemon calls have no timeout. */
  #turn(generation: number, earlier: Promise<unknown>): Promise<void> {
    return new Promise((resolve, reject) => {
      const settle = (check: () => void) => {
        offStatus();
        this.hub.clock.clearTimeout(timer);
        try {
          check();
          resolve();
        } catch (error) {
          reject(error);
        }
      };
      const connected = () => void requireConnection(this.hub, generation);
      const offStatus = this.hub.status.subscribe(() => {
        if (this.hub.generation !== generation) settle(connected);
      });
      const timer = this.hub.clock.setTimeout(
        () =>
          settle(() => {
            throw new Error("Another operation is still running for this session, so this change was not made.");
          }),
        TURN_LIMIT_MS,
      );
      void earlier.then(() => settle(connected));
    });
  }

  /**
   * A launch acknowledgement may precede the catalog entry, so the catalog held when it
   * arrives does not count: wait for the next one, a read started now or a later push.
   */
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
        const entry = this.hub.sessions.get().find((session) => session.name === name && accept(session));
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
      const offCatalog = this.hub.sessions.subscribe(check);
      const timer = this.hub.clock.setTimeout(() => {
        finish();
        reject(new Error(`The daemon accepted the request, but ${name} has not appeared in the catalog.`));
      }, 10_000);
      void this.hub.refreshSessions(generation);
    });
  }
}
