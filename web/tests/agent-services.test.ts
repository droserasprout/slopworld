import { create, type MessageInitShape, toBinary } from "@bufbuild/protobuf";
import { describe, expect, it, vi } from "vitest";
import { Sessions } from "../src/app/services/sessions";
import { Tasks } from "../src/app/services/tasks";
import { createUsage } from "../src/app/services/usage";
import { resetDeadline } from "../src/app/services/usageFormat";
import { Hub } from "../src/hub/hub";
import { Value } from "../src/hub/value";
import {
  AckSchema,
  ConfigResultSchema,
  EventSchema,
  SessionResultSchema,
  SessionsReplySchema,
  type SessionViewSchema,
  type Task,
  TaskResultSchema,
  TaskSchema,
  TasksReplySchema,
  UsageSnapshotSchema,
} from "../src/protocol/gen/slopworld_pb";
import type { DaemonSocket, HttpMethod, SocketHandlers, Transport } from "../src/transport/types";
import { wantedKey } from "../src/views/tasks/fullTasks";
import { deferred, ManualClock, tick } from "./support";

type SessionInit = MessageInitShape<typeof SessionViewSchema>;

const ack = toBinary(AckSchema, create(AckSchema, { ok: true }));
const catalogBytes = (sessions: SessionInit[]) =>
  toBinary(SessionsReplySchema, create(SessionsReplySchema, { sessions }));
const agent = (name: string, stateId: string, runId = 1n): SessionInit => ({
  name,
  launch: { stateId },
  runtime: { alive: true, runId },
});

class TestDaemon implements Transport {
  readonly kind = "browser";
  readonly sockets: SocketHandlers[] = [];
  sessions: SessionInit[] = [];
  nextCatalog?: Promise<Uint8Array>;
  nextUpdate?: Promise<Uint8Array>;
  /** Refuses the next create; `sessions` says whether the agent was saved before that. */
  createError?: Error;
  workerFailure = false;
  usage = create(UsageSnapshotSchema);
  calls: string[] = [];

  async http(method: HttpMethod, path: string): Promise<Uint8Array> {
    this.calls.push(`${method} ${path}`);
    if (path === "/api/sessions") {
      if (method === "POST") {
        if (this.createError) throw this.createError;
        return ack;
      }
      if (this.nextCatalog) {
        const reply = this.nextCatalog;
        this.nextCatalog = undefined;
        return reply;
      }
      return catalogBytes(this.sessions);
    }
    if (method === "PUT" && path.startsWith("/api/sessions/")) return this.nextUpdate ?? ack;
    if (path.startsWith("/api/templates/"))
      return toBinary(SessionResultSchema, create(SessionResultSchema, { ok: true, session: "derived" }));
    if (path === "/api/config") {
      return toBinary(
        ConfigResultSchema,
        create(ConfigResultSchema, {
          values: { session: [{ name: "old", stateId: "original", sandbox: ["pinned"], autostart: false }] },
        }),
      );
    }
    if (path === "/api/workers") {
      this.workerFailure = true;
      throw new Error("worker failed to start");
    }
    if (path === "/api/tasks?all=true&summary=true") {
      const tasks = this.workerFailure ? [{ id: "recorded", status: "failed" }] : [];
      return toBinary(TasksReplySchema, create(TasksReplySchema, { tasks }));
    }
    if (path === "/api/usage") return toBinary(UsageSnapshotSchema, this.usage);
    return new Uint8Array();
  }

  async connect(handlers: SocketHandlers): Promise<DaemonSocket> {
    this.sockets.push(handlers);
    // Like `send_initial_snapshot`: the catalog and usage follow the open socket.
    setTimeout(() => {
      handlers.message(
        toBinary(
          EventSchema,
          create(EventSchema, {
            payload: { case: "sessions", value: { sessions: this.sessions } },
          }),
        ),
      );
      handlers.message(toBinary(EventSchema, create(EventSchema, { payload: { case: "usage", value: this.usage } })));
    }, 0);
    return { send() {}, close() {} };
  }

  /** Like `announce_sessions`: the push carries the whole current catalog. */
  pushSessions() {
    this.sockets.at(-1)!.message(
      toBinary(
        EventSchema,
        create(EventSchema, {
          payload: { case: "sessions", value: { sessions: this.sessions } },
        }),
      ),
    );
  }

  /** The daemon pushes the whole snapshot; the client applies it whole. */
  pushUsage() {
    this.sockets.at(-1)!.message(
      toBinary(
        EventSchema,
        create(EventSchema, {
          payload: { case: "usage", value: this.usage },
        }),
      ),
    );
  }
}

async function setup(initial: SessionInit[] = []) {
  const daemon = new TestDaemon();
  daemon.sessions = initial;
  const clock = new ManualClock();
  const hub = new Hub(daemon, clock);
  const sessions = new Sessions(hub);
  hub.start();
  await tick();
  return { daemon, hub, clock, sessions };
}

describe("session handoffs", () => {
  it("opens a launch from the next pushed catalog and drops a read the push overtook", async () => {
    const { daemon, hub, sessions, clock } = await setup();
    // The hub's own timers (the connection's backoff reset) are not the handoff's.
    const timers = clock.timers.size;
    const older = deferred<Uint8Array>();
    daemon.nextCatalog = older.promise;
    const handoff = vi.fn();
    const launch = sessions.create({ name: "fresh" }).then(handoff);
    await tick();
    // A catalog announced before the launch landed does not list it yet.
    daemon.pushSessions();
    await tick();
    expect(handoff).not.toHaveBeenCalled();

    daemon.sessions = [agent("fresh", "new")];
    daemon.pushSessions();
    await launch;
    older.resolve(catalogBytes([]));
    await tick();

    expect(handoff).toHaveBeenCalledExactlyOnceWith({
      session: expect.objectContaining({ name: "fresh" }),
      started: true,
    });
    expect(hub.sessions.get().map(({ name }) => name)).toEqual(["fresh"]);
    expect(clock.timers.size).toBe(timers);
  });

  it("hands off the session the daemon created from a template", async () => {
    const { daemon, sessions } = await setup();
    const launch = sessions.create({ name: "asked" }, "tmpl");
    await tick();
    daemon.sessions = [agent("derived", "new")];
    daemon.pushSessions();
    await expect(launch).resolves.toMatchObject({ session: { name: "derived" } });
  });

  it("leaves a new agent's start to the caller unless the daemon autostarts it", async () => {
    const { daemon, sessions } = await setup();
    const stopped = { name: "plain", launch: { stateId: "new" }, runtime: { alive: false } };
    daemon.sessions = [stopped, { ...stopped, name: "auto" }];
    expect((await sessions.create({ name: "plain" })).started).toBe(false);
    // The catalog may not show the daemon's start yet; a second one would be refused.
    expect((await sessions.create({ name: "auto", autostart: true })).started).toBe(true);
  });

  it("keeps an autostart agent that was saved but did not start", async () => {
    const { daemon, sessions } = await setup();
    daemon.createError = new Error("claude is not installed");
    await expect(sessions.create({ name: "auto", autostart: true })).rejects.toThrow("not installed");

    daemon.sessions = [{ name: "auto", launch: { stateId: "new" }, runtime: { alive: false } }];
    await expect(sessions.create({ name: "auto", autostart: true })).resolves.toMatchObject({
      session: { name: "auto" },
      started: false,
    });
    // Now the name is taken, so an error means that nothing was saved.
    await expect(sessions.create({ name: "auto", autostart: true })).rejects.toThrow("not installed");
  });

  it("a launch that never appears rejects after the grace period and leaves no subscribers or timers", async () => {
    const { daemon, hub, sessions, clock } = await setup();
    const timers = clock.timers.size;
    const outcome = sessions.create({ name: "ghost" }).then(
      () => "opened",
      (error: Error) => error.message,
    );
    await tick();
    expect(clock.timers.size).toBe(timers + 1);
    clock.fire();
    expect(await outcome).toMatch(/ghost has not appeared in the catalog/);
    expect(clock.timers.size).toBe(0);
    const reads = vi.spyOn(hub.sessions, "get");
    daemon.sessions = [agent("ghost", "late")];
    daemon.pushSessions();
    expect(reads).not.toHaveBeenCalled();
    expect(clock.timers.size).toBe(0);
  });

  it("applies a session push without reading the catalog over HTTP", async () => {
    const { daemon, hub } = await setup([agent("idle", "original")]);
    daemon.calls = [];
    daemon.sessions = [
      { name: "idle", launch: { stateId: "original" }, runtime: { alive: true, runId: 1n, state: "working" } },
    ];
    daemon.pushSessions();
    await tick();
    expect(hub.sessions.get()[0]?.runtime?.state).toBe("working");
    expect(daemon.calls).toEqual([]);
  });

  it("uses the saved draft, waits for rename acknowledgement, and keeps the original identity", async () => {
    const { daemon, hub, sessions } = await setup([agent("old", "original")]);
    const source = hub.sessions.get()[0]!;
    const draft = await sessions.loadDraft(source);
    expect(draft).toMatchObject({ sandbox: ["pinned"], autostart: false, stateId: "original" });
    expect(draft.network).toBeUndefined();

    const update = deferred<Uint8Array>();
    daemon.nextUpdate = update.promise;
    const handoff = vi.fn();
    const rename = sessions.update(source, { ...draft, name: "new" }, handoff);

    // Another session took the new name: not this record.
    daemon.sessions = [agent("new", "other")];
    daemon.pushSessions();
    await tick();
    expect(handoff).not.toHaveBeenCalled();

    update.resolve(ack);
    await tick();
    expect(handoff).not.toHaveBeenCalled();

    daemon.sessions = [agent("new", "original")];
    daemon.pushSessions();
    await rename;
    expect(handoff).toHaveBeenCalledExactlyOnceWith("new");
  });

  it("leaves the terminal binding in place on rename failure and allows retry", async () => {
    const { daemon, hub, sessions } = await setup([agent("old", "original")]);
    const source = hub.sessions.get()[0]!;
    const update = deferred<Uint8Array>();
    daemon.nextUpdate = update.promise;
    const handoff = vi.fn();
    const rename = sessions.update(source, { name: "new" }, handoff);
    const error = expect(rename).rejects.toThrow("validation failed");
    update.reject(new Error("validation failed"));
    await error;
    expect(handoff).not.toHaveBeenCalled();

    daemon.nextUpdate = undefined;
    daemon.sessions = [agent("new", "original")];
    await sessions.update(source, { name: "new" }, handoff);
    expect(handoff).toHaveBeenCalledExactlyOnceWith("new");
  });

  it("abandons an old launch handoff on reconnect and accepts the new generation's catalog", async () => {
    const { daemon, hub, sessions, clock } = await setup();
    const older = deferred<Uint8Array>();
    daemon.nextCatalog = older.promise;
    const launch = sessions.create({ name: "lost" });
    const rejection = expect(launch).rejects.toThrow("Connection changed");
    await tick();
    daemon.sockets[0]!.closed("network changed");
    await rejection;

    daemon.sessions = [agent("current", "new")];
    clock.fire();
    await tick();
    older.resolve(catalogBytes([agent("lost", "old")]));
    await tick();
    expect(hub.sessions.get().map(({ name }) => name)).toEqual(["current"]);
  });

  it("rejects lifecycle commands targeting a replaced run before sending the mutation", async () => {
    const { daemon, hub, sessions } = await setup([agent("stable", "original")]);
    const source = hub.sessions.get()[0]!;
    daemon.sessions = [agent("stable", "original", 2n)];
    daemon.pushSessions();
    await expect(sessions.action(source, "stop")).rejects.toThrow("session has changed");
    expect(daemon.calls).not.toContain("POST /api/sessions/stable/stop");
  });
});

describe("task and usage refresh", () => {
  it("keeps the held task list while its revision is current", async () => {
    const daemon = { revision: "boot-1", tasks: [{ id: "a", status: "queued" }] };
    const reads: string[] = [];
    const transport: Transport = {
      kind: "browser",
      async http(_method, url) {
        if (!url.startsWith("/api/tasks")) return new Uint8Array();
        reads.push(url);
        const since = new URL(url, "http://daemon").searchParams.get("since");
        const { revision, tasks } = daemon;
        const reply = since === revision ? { revision, unchanged: true } : { revision, tasks };
        return toBinary(TasksReplySchema, create(TasksReplySchema, reply));
      },
      async connect(): Promise<DaemonSocket> {
        return { send() {}, close() {} };
      },
    };
    const hub = new Hub(transport);
    hub.start();
    await tick();
    const tasks = new Tasks(hub);
    const release = tasks.retain();
    await tasks.feed.refresh();
    const held = tasks.feed.value.get();
    // The retain's own read is in flight, so the refresh joins one trailing read behind it.
    expect(reads).toEqual(["/api/tasks?all=true&summary=true", "/api/tasks?all=true&summary=true&since=boot-1"]);
    expect(held?.map(({ id }) => id)).toEqual(["a"]);

    await tasks.feed.refresh();
    expect(reads.at(-1)).toBe("/api/tasks?all=true&summary=true&since=boot-1");
    expect(tasks.feed.value.get()).toBe(held);

    daemon.tasks = [...daemon.tasks, { id: "b", status: "done" }];
    daemon.revision = "boot-2";
    await tasks.feed.refresh();
    expect(tasks.feed.value.get()?.map(({ id }) => id)).toEqual(["a", "b"]);

    // A restarted daemon starts another revision, so the list is read again in full.
    const beforeRestart = tasks.feed.value.get();
    daemon.revision = "next-boot-2";
    await tasks.feed.refresh();
    expect(reads.at(-1)).toBe("/api/tasks?all=true&summary=true&since=boot-2");
    expect(tasks.feed.value.get()).not.toBe(beforeRestart);
    expect(tasks.feed.value.get()?.map(({ id }) => id)).toEqual(["a", "b"]);
    release();
    hub.stop();
  });

  it("reads a whole task once per change, shared by every reader, and keeps it on failure", async () => {
    const whole = { a: { id: "a", body: "full a", updatedMs: 1n }, b: { id: "b", body: "full b", updatedMs: 1n } };
    const reads: string[] = [];
    let failing = false;
    const gate = deferred<void>();
    const transport: Transport = {
      kind: "browser",
      async http(_method, url) {
        const match = /^\/api\/tasks\/(\w+)/u.exec(url);
        if (!match) return new Uint8Array();
        reads.push(match[1]!);
        await gate.promise;
        if (failing) throw new Error("offline");
        const task = whole[match[1] as keyof typeof whole];
        return toBinary(TaskResultSchema, create(TaskResultSchema, { task }));
      },
      async connect(): Promise<DaemonSocket> {
        return { send() {}, close() {} };
      },
    };
    const hub = new Hub(transport);
    hub.start();
    await tick();
    const tasks = new Tasks(hub);
    const row = (id: "a" | "b", updatedMs: bigint) => create(TaskSchema, { id, updatedMs });

    // Two views asking for the same row at once share one read.
    const first = tasks.whole(row("a", 1n));
    const second = tasks.whole(row("a", 1n));
    gate.resolve();
    expect((await first)?.body).toBe("full a");
    expect(await second).toBe(await first);
    expect(reads).toEqual(["a"]);

    // An unchanged row is served from the held task; another task reads on its own.
    await tasks.whole(row("a", 1n));
    await tasks.whole(row("b", 1n));
    expect(reads).toEqual(["a", "b"]);

    // Only the task whose row moved is read again.
    whole.a = { ...whole.a, body: "full a, progressed", updatedMs: 2n };
    expect((await tasks.whole(row("a", 2n)))?.body).toBe("full a, progressed");
    await tasks.whole(row("b", 1n));
    expect(reads).toEqual(["a", "b", "a"]);

    // A failed read keeps the last whole task.
    failing = true;
    expect((await tasks.whole(row("b", 3n)))?.body).toBe("full b");
    hub.stop();
  });

  it("publishes a retried whole read to every reader and asks again while a shown task is stale", async () => {
    let failing = true;
    const call = vi.fn(async () => {
      if (failing) throw new Error("offline");
      return { task: create(TaskSchema, { id: "a", body: "full a", updatedMs: 2n }) };
    });
    const tasks = new Tasks({ call, endpointIdentity: new Value<number | undefined>(1) } as unknown as Hub);
    const row = create(TaskSchema, { id: "a", updatedMs: 2n });
    expect(await tasks.whole(row)).toBeUndefined();
    // Still missing, so the next poll changes what the view wants; once read, it does not.
    expect(wantedKey([row], tasks.wholeTasks.get(), 1)).not.toBe(wantedKey([row], tasks.wholeTasks.get(), 2));
    failing = false;
    expect((await tasks.whole(row))?.body).toBe("full a");
    // Every view reads the shared cache, not its own copy of the answer.
    expect(tasks.wholeTasks.get().get("a")?.body).toBe("full a");
    expect(wantedKey([row], tasks.wholeTasks.get(), 2)).toBe(wantedKey([row], tasks.wholeTasks.get(), 3));
    expect(call).toHaveBeenCalledTimes(2);
  });

  it("starts the whole-task cache over on another daemon and drops reads to the previous one", async () => {
    const endpointIdentity = new Value<number | undefined>(1);
    const answers: ReturnType<typeof deferred<{ task: Task }>>[] = [];
    const call = vi.fn(() => {
      const answer = deferred<{ task: Task }>();
      answers.push(answer);
      return answer.promise;
    });
    const tasks = new Tasks({ call, endpointIdentity } as unknown as Hub);
    const row = create(TaskSchema, { id: "a", updatedMs: 1n });
    const first = tasks.whole(row);
    answers[0]!.resolve({ task: create(TaskSchema, { id: "a", body: "old daemon", updatedMs: 5n }) });
    await first;
    const late = tasks.whole(create(TaskSchema, { id: "a", updatedMs: 6n }));
    endpointIdentity.set(2);
    expect(tasks.wholeTasks.get().size).toBe(0);
    // The same ID on the new daemon is read from it, however new the old answer was.
    const fresh = tasks.whole(row);
    expect(call).toHaveBeenCalledTimes(3);
    answers[1]!.resolve({ task: create(TaskSchema, { id: "a", body: "old daemon, later", updatedMs: 6n }) });
    expect(await late).toBeUndefined();
    answers[2]!.resolve({ task: create(TaskSchema, { id: "a", body: "new daemon", updatedMs: 1n }) });
    expect((await fresh)?.body).toBe("new daemon");
    expect(tasks.wholeTasks.get().get("a")?.body).toBe("new daemon");
  });

  it("shows a recorded worker failure even if the spawn request fails", async () => {
    const { hub } = await setup();
    const tasks = new Tasks(hub);
    const release = tasks.retain();
    try {
      await expect(tasks.spawn({ template: "codex" })).rejects.toThrow("failed to start");
      expect(tasks.feed.value.get()).toEqual([expect.objectContaining({ id: "recorded", status: "failed" })]);
    } finally {
      release();
    }
  });

  it("uses each provider's last-good poll as the countdown anchor", async () => {
    const { daemon, hub } = await setup();
    const usage = createUsage(hub);
    const release = usage.retain();
    const row = {
      key: "codex-5h",
      provider: "codex",
      source: "codex",
      poll: true,
      stale: true,
      window: { resetsIn: 30n },
    };
    daemon.usage = create(UsageSnapshotSchema, { fetchedMs: 10_000n, sourceFetchedMs: { codex: 1000n }, rows: [row] });
    daemon.pushUsage();
    await tick();
    const snapshot = usage.value.get()!;
    expect(snapshot.fetchedMs).toBe(10_000n);
    expect(resetDeadline(snapshot, snapshot.rows[0]!)).toBe(31_000);
    release();
  });
});
