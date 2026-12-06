import { create, toBinary } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { Hub, type HubClock } from "../src/hub/hub";
import { Resource } from "../src/hub/resource";
import { EventSchema } from "../src/protocol/gen/slopworld_pb";
import type { DaemonSocket, SocketHandlers, Transport } from "../src/transport/types";

const clock: HubClock = { setTimeout: () => 0, clearTimeout: () => {} };

class Socketed implements Transport {
  readonly kind = "browser";
  handlers: SocketHandlers | null = null;
  async http(): Promise<Uint8Array> {
    return new Uint8Array();
  }
  async connect(handlers: SocketHandlers): Promise<DaemonSocket> {
    this.handlers = handlers;
    return { send() {}, close() {} };
  }
}

const tick = () => new Promise((r) => setTimeout(r, 0));

function deferred<T>() {
  let resolve!: (v: T) => void;
  const promise = new Promise<T>((r) => (resolve = r));
  return { promise, resolve };
}

describe("Resource", () => {
  it("keeps the newest read when older ones settle later", async () => {
    const transport = new Socketed();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    const reads = [deferred<string>(), deferred<string>()];
    let n = 0;
    const resource = new Resource(hub, { load: () => reads[n++]!.promise });
    resource.retain();
    void resource.refresh();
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
    // A third read starts while the second, which superseded the first, is still out.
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
    // Fire the retry; the new connection starts the snapshot's grace period.
    for (const fire of timers.splice(0)) fire();
    await tick();
    loads = 0;
    transport.handlers!.message(
      toBinary(EventSchema, create(EventSchema, { payload: { case: "projects", value: {} } })),
    );
    // The grace period ends while the push's read is still out.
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
  });
});
