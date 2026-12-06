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
