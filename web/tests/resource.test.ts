import { create, toBinary } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { Hub, type HubClock } from "../src/hub/hub";
import { Resource } from "../src/hub/resource";
import { EventSchema } from "../src/protocol/gen/slopworld_pb";
import type { DaemonSocket, SocketHandlers, Transport } from "../src/transport/types";

const clock: HubClock = { setTimeout: () => 0, clearTimeout: () => {} };

class ManualClock implements HubClock {
  #id = 0;
  readonly timers = new Map<number, { callback: () => void; ms: number }>();
  setTimeout(callback: () => void, ms: number): unknown {
    this.timers.set(++this.#id, { callback, ms });
    return this.#id;
  }
  clearTimeout(handle: unknown): void {
    this.timers.delete(handle as number);
  }
  fire(): void {
    const timers = [...this.timers.values()];
    this.timers.clear();
    for (const timer of timers) timer.callback();
  }
}

class Socketed implements Transport {
  readonly kind = "browser";
  handlers: SocketHandlers | null = null;
  endpointIdentity: number | undefined;
  async http(): Promise<Uint8Array> {
    return new Uint8Array();
  }
  async connect(handlers: SocketHandlers): Promise<DaemonSocket> {
    this.handlers = handlers;
    return { endpointIdentity: this.endpointIdentity, send() {}, close() {} };
  }
}

const tick = () => new Promise((r) => setTimeout(r, 0));

function deferred<T>() {
  let resolve!: (v: T) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

const libraryPush = (name: string) =>
  toBinary(EventSchema, create(EventSchema, { payload: { case: "library", value: { library: [{ name }] } } }));

describe("Resource", () => {
  it("coalesces refreshes during a read into one trailing read", async () => {
    const transport = new Socketed();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    const reads: ReturnType<typeof deferred<string>>[] = [];
    const resource = new Resource(hub, {
      load: () => {
        const read = deferred<string>();
        reads.push(read);
        return read.promise;
      },
      refreshOn: ["projects"],
    });
    resource.retain();
    const push = () =>
      transport.handlers!.message(
        toBinary(EventSchema, create(EventSchema, { payload: { case: "projects", value: {} } })),
      );
    // A burst of pushes and a mutation's own reload while the first read is in flight.
    push();
    push();
    const own = resource.refresh();
    push();
    await tick();
    expect(reads.length).toBe(1);
    reads[0]!.resolve("before the burst");
    await tick();
    expect(reads.length).toBe(2);
    let done = false;
    void own.then(() => (done = true));
    await tick();
    expect(done).toBe(false);
    reads[1]!.resolve("after the burst");
    await own;
    expect(resource.value.get()).toBe("after the burst");
    expect(reads.length).toBe(2);
  });

  it("starts a new read at once when a publish superseded the one in flight", async () => {
    const transport = new Socketed();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    const reads: ReturnType<typeof deferred<string>>[] = [];
    const resource = new Resource(hub, {
      load: () => {
        const read = deferred<string>();
        reads.push(read);
        return read.promise;
      },
    });
    void resource.refresh();
    // Queued behind the first read, then served by the read that replaces it.
    const queued = resource.refresh();
    resource.publish("published");
    const fresh = resource.refresh();
    await tick();
    expect(reads.length).toBe(2);
    reads[1]!.resolve("fresh");
    await fresh;
    expect(resource.value.get()).toBe("fresh");
    let done = false;
    void queued.then(() => (done = true));
    await tick();
    expect(done).toBe(false);
    reads[0]!.resolve("superseded");
    await queued;
    expect(resource.value.get()).toBe("fresh");
    expect(resource.loading.get()).toBe(false);
    expect(reads.length).toBe(2);
  });

  it("keeps the newest read when one from a replaced connection settles later", async () => {
    const manual = new ManualClock();
    const transport = new Socketed();
    const hub = new Hub(transport, manual);
    hub.start();
    await tick();
    const reads: ReturnType<typeof deferred<string>>[] = [];
    const resource = new Resource(hub, {
      load: () => {
        const read = deferred<string>();
        reads.push(read);
        return read.promise;
      },
    });
    resource.retain();
    transport.handlers!.closed("gone");
    manual.fire();
    await tick();
    expect(reads.length).toBe(2);
    reads[1]!.resolve("new");
    await tick();
    reads[0]!.resolve("old");
    await tick();
    expect(resource.value.get()).toBe("new");
  });

  it("resolves a refresh only after the newest overlapping read publishes", async () => {
    const transport = new Socketed();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    const reads = [deferred<string>(), deferred<string>(), deferred<string>()];
    let n = 0;
    const resource = new Resource(hub, { load: () => reads[n++]!.promise });
    const a = resource.refresh();
    let done = false;
    void a.then(() => (done = true));
    void resource.refresh();
    reads[0]!.resolve("a");
    await tick();
    void resource.refresh();
    reads[1]!.resolve("b");
    await tick();
    expect(done).toBe(false);
    reads[2]!.resolve("c");
    await a;
    expect(resource.value.get()).toBe("c");
  });

  it("reads a snapshot once when its push arrives, however slow the read", async () => {
    const transport = new Socketed();
    const timers: (() => void)[] = [];
    const slowClock: HubClock = {
      setTimeout: (callback) => timers.push(callback),
      clearTimeout: (handle) => {
        timers[(handle as number) - 1] = () => undefined;
      },
    };
    const hub = new Hub(transport, slowClock);
    hub.start();
    await tick();
    let loads = 0;
    const read = deferred<string>();
    const resource = new Resource(hub, {
      load: () => (++loads, read.promise),
      refreshOn: ["projects"],
      snapshot: true,
    });
    resource.retain();
    hub.reconnect("test");
    for (const fire of timers.splice(0)) fire();
    await tick();
    loads = 0;
    transport.handlers!.message(
      toBinary(EventSchema, create(EventSchema, { payload: { case: "projects", value: {} } })),
    );
    for (const fire of timers.splice(0)) fire();
    expect(loads).toBe(1);
    read.resolve("catalog");
  });

  it("refreshes on a named push instead of trusting it", async () => {
    const transport = new Socketed();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    let loads = 0;
    const resource = new Resource(hub, { load: async () => ++loads, refreshOn: ["projects"] });
    resource.retain();
    await tick();
    expect(resource.value.get()).toBe(1);
    transport.handlers!.message(
      toBinary(EventSchema, create(EventSchema, { payload: { case: "projects", value: {} } })),
    );
    await tick();
    expect(resource.value.get()).toBe(2);
  });

  it("drops a read that started on a replaced connection", async () => {
    const transport = new Socketed();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    const read = deferred<string>();
    const resource = new Resource(hub, { load: () => read.promise });
    resource.retain();
    transport.handlers!.closed("gone");
    read.resolve("stale");
    await tick();
    expect(resource.value.get()).toBeNull();
  });

  it("clears loading when a read in flight settles after an offline refresh", async () => {
    const transport = new Socketed();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    const read = deferred<string>();
    const resource = new Resource(hub, { load: () => read.promise });
    resource.retain();
    expect(resource.loading.get()).toBe(true);
    transport.handlers!.closed("gone");
    // A poll while offline reads nothing and must not orphan the read in flight.
    await resource.refresh();
    read.resolve("stale");
    await tick();
    expect(resource.loading.get()).toBe(false);
    expect(resource.value.get()).toBeNull();
  });

  it("a direct push wins over a read that started before it", async () => {
    const transport = new Socketed();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    const read = deferred<string>();
    const resource = new Resource<string, "library">(hub, {
      load: () => read.promise,
      refreshOn: ["library"],
      applyPush: (_, reply) => reply.library.map((item) => item.name).join(","),
    });
    resource.retain();
    expect(resource.loading.get()).toBe(true);
    transport.handlers!.message(libraryPush("pushed"));
    expect(resource.value.get()).toBe("pushed");
    expect(resource.loading.get()).toBe(false);
    read.resolve("stale");
    await tick();
    expect(resource.value.get()).toBe("pushed");
  });

  it("keeps the newest build of an ordered value, whichever path delivers it last", async () => {
    const manual = new ManualClock();
    const transport = new Socketed();
    const hub = new Hub(transport, manual);
    hub.start();
    await tick();
    const reads: ReturnType<typeof deferred<string>>[] = [];
    const resource = new Resource<string, "library">(hub, {
      load: () => {
        const read = deferred<string>();
        reads.push(read);
        return read.promise;
      },
      refreshOn: ["library"],
      applyPush: (_, reply) => reply.library.map((item) => item.name).join(","),
      stale: (next, current) => Number(next) < Number(current),
    });
    resource.retain();
    transport.handlers!.message(libraryPush("2"));
    reads[0]!.resolve("1");
    await tick();
    expect(resource.value.get()).toBe("2");

    // A refresh builds 4; a push built earlier (3) lands first and must not drop the read.
    const refreshed = resource.refresh();
    transport.handlers!.message(libraryPush("3"));
    expect(resource.value.get()).toBe("3");
    reads[1]!.resolve("4");
    await refreshed;
    expect(resource.value.get()).toBe("4");
    expect(resource.loading.get()).toBe(false);

    // A push built before that read, released last, changes nothing.
    transport.handlers!.message(libraryPush("3"));
    expect(resource.value.get()).toBe("4");

    // A new connection's daemon numbers afresh, so its first value is taken as is.
    transport.handlers!.closed("gone");
    manual.fire();
    await tick();
    transport.handlers!.message(libraryPush("1"));
    expect(resource.value.get()).toBe("1");
  });

  it("a failed read sets error and the next success clears it; a superseded failure is ignored", async () => {
    const transport = new Socketed();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    const reads: ReturnType<typeof deferred<string>>[] = [];
    const resource = new Resource(hub, {
      load: () => {
        const read = deferred<string>();
        reads.push(read);
        return read.promise;
      },
    });
    resource.retain();
    reads[0]!.reject(new Error("boom"));
    await tick();
    expect(resource.error.get()).toBe("boom");
    expect(resource.loading.get()).toBe(false);

    void resource.refresh();
    reads[1]!.resolve("ok");
    await tick();
    expect(resource.error.get()).toBeNull();
    expect(resource.value.get()).toBe("ok");

    // A failure that a trailing read follows is replaced by that read's result.
    void resource.refresh();
    void resource.refresh();
    reads[2]!.reject(new Error("failed before the trailing read"));
    await tick();
    reads[3]!.resolve("newest");
    await tick();
    expect(resource.error.get()).toBeNull();
    expect(resource.value.get()).toBe("newest");

    // A failure from a replaced connection is ignored.
    void resource.refresh();
    transport.handlers!.closed("gone");
    reads[4]!.reject(new Error("superseded"));
    await tick();
    expect(resource.error.get()).toBeNull();
  });

  it("after the last release, pushes and reconnects no longer refresh", async () => {
    const manual = new ManualClock();
    const transport = new Socketed();
    const hub = new Hub(transport, manual);
    hub.start();
    await tick();
    let loads = 0;
    const resource = new Resource(hub, { load: async () => ++loads, refreshOn: ["projects"] });
    const first = resource.retain();
    const second = resource.retain();
    await tick();
    expect(loads).toBe(1);
    first();
    first();
    transport.handlers!.message(
      toBinary(EventSchema, create(EventSchema, { payload: { case: "projects", value: {} } })),
    );
    await tick();
    expect(loads).toBe(2);

    second();
    transport.handlers!.message(
      toBinary(EventSchema, create(EventSchema, { payload: { case: "projects", value: {} } })),
    );
    transport.handlers!.closed("gone");
    manual.fire();
    await tick();
    expect(hub.status.get().kind).toBe("connected");
    expect(loads).toBe(2);
    expect(resource.value.get()).toBe(2);
  });

  it("an endpoint identity change drops the cached value and a read from the old endpoint", async () => {
    const manual = new ManualClock();
    const transport = new Socketed();
    const hub = new Hub(transport, manual);
    hub.start();
    await tick();
    const reads: ReturnType<typeof deferred<string>>[] = [];
    const resource = new Resource(hub, {
      load: () => {
        const read = deferred<string>();
        reads.push(read);
        return read.promise;
      },
    });
    resource.retain();
    reads[0]!.resolve("first daemon");
    await tick();
    expect(resource.value.get()).toBe("first daemon");
    void resource.refresh();
    expect(resource.loading.get()).toBe(true);

    transport.endpointIdentity = 2;
    transport.handlers!.closed("gone");
    manual.fire();
    await tick();
    expect(resource.value.get()).toBeNull();
    expect(reads.length).toBe(3);
    reads[1]!.resolve("first daemon again");
    await tick();
    expect(resource.value.get()).toBeNull();
    reads[2]!.resolve("second daemon");
    await tick();
    expect(resource.value.get()).toBe("second daemon");
  });

  it("two concurrent refresh() callers both resolve once the newest read settles", async () => {
    const transport = new Socketed();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    const reads: ReturnType<typeof deferred<string>>[] = [];
    const resource = new Resource(hub, {
      load: () => {
        const read = deferred<string>();
        reads.push(read);
        return read.promise;
      },
    });
    resource.retain();
    const settled: string[] = [];
    void resource.refresh().then(() => settled.push(`older saw ${resource.value.get()}`));
    void resource.refresh().then(() => settled.push(`newer saw ${resource.value.get()}`));
    reads[0]!.resolve("first");
    await tick();
    expect(settled).toEqual([]);
    expect(reads.length).toBe(2);
    reads[1]!.resolve("second");
    await tick();
    expect(settled.sort()).toEqual(["newer saw second", "older saw second"]);
  });

  describe("snapshot values", () => {
    function setup() {
      const timers: (() => void)[] = [];
      const manual: HubClock = { setTimeout: (callback) => timers.push(callback), clearTimeout: () => {} };
      const transport = new Socketed();
      const hub = new Hub(transport, manual);
      let loads = 0;
      const resource = new Resource<string, "library">(hub, {
        load: async () => `read ${++loads}`,
        refreshOn: ["library"],
        applyPush: (_, reply) => reply.library.map((item) => item.name).join(","),
        snapshot: true,
      });
      resource.retain();
      const push = (name: string) =>
        transport.handlers!.message(
          toBinary(
            EventSchema,
            create(EventSchema, {
              payload: { case: "library", value: { library: [{ name }] } },
            }),
          ),
        );
      return { hub, resource, timers, push, loads: () => loads };
    }

    it("takes the connect push instead of reading over HTTP", async () => {
      const { hub, resource, timers, push, loads } = setup();
      hub.start();
      await tick();
      push("pushed");
      for (const timer of timers) timer();
      await tick();
      expect(resource.value.get()).toBe("pushed");
      expect(loads()).toBe(0);
    });

    it("reads when the connect push never comes", async () => {
      const { hub, resource, timers, loads } = setup();
      hub.start();
      await tick();
      for (const timer of timers) timer();
      await tick();
      expect(resource.value.get()).toBe("read 1");
      expect(loads()).toBe(1);
    });

    it("a snapshot wait from a replaced connection does not read", async () => {
      // This clock cannot cancel, so the first connection's grace timer still fires.
      const { hub, timers, loads } = setup();
      const transport = hub.transport as Socketed;
      hub.start();
      await tick();
      const [firstWait] = timers.splice(0);
      transport.handlers!.closed("gone");
      for (const retry of timers.splice(0)) retry();
      await tick();
      expect(hub.status.get().kind).toBe("connected");
      firstWait!();
      await tick();
      expect(loads()).toBe(0);
      for (const timer of timers.splice(0)) timer();
      await tick();
      expect(loads()).toBe(1);
    });
  });
});
