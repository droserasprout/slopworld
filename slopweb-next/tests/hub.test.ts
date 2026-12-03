import { create, toBinary } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { Hub, type HubClock } from "../src/hub/hub";
import { EventSchema, SessionsReplySchema, fromBinaryClient } from "./support";
import type { DaemonSocket, SocketHandlers, Transport } from "../src/transport/types";

class FakeClock implements HubClock {
  timers: (() => void)[] = [];
  setTimeout(callback: () => void): unknown {
    this.timers.push(callback);
    return this.timers.length;
  }
  clearTimeout(): void {}
  fire(): void {
    const timers = this.timers;
    this.timers = [];
    timers.forEach((t) => t());
  }
}

class FakeTransport implements Transport {
  readonly kind = "browser";
  sockets: { handlers: SocketHandlers; sent: Uint8Array[]; closed: boolean }[] = [];
  httpSessions: string[][] = [];
  pendingHttp: ((bytes: Uint8Array) => void)[] = [];

  http(_method: string, path: string): Promise<Uint8Array> {
    if (path === "/api/sessions") return new Promise((resolve) => this.pendingHttp.push(resolve));
    return Promise.reject(new Error("unavailable"));
  }

  async connect(handlers: SocketHandlers): Promise<DaemonSocket> {
    const record = { handlers, sent: [] as Uint8Array[], closed: false };
    this.sockets.push(record);
    return { send: (b) => record.sent.push(b), close: () => (record.closed = true) };
  }
}

const sessionsBytes = (...names: string[]) =>
  toBinary(SessionsReplySchema, create(SessionsReplySchema, { sessions: names.map((name) => ({ name })) }));
const pushSessions = (...names: string[]) =>
  toBinary(EventSchema, create(EventSchema, { payload: { case: "sessions", value: { sessions: names.map((name) => ({ name })) } } }));
const screenEvent = (name: string, seq: bigint, lines: string[], baseSeq?: bigint) =>
  toBinary(EventSchema, create(EventSchema, { payload: { case: "screen", value: { name, seq, lines, baseSeq, deltaRows: baseSeq ? [0] : [] } } }));
const tick = () => new Promise((r) => setTimeout(r, 0));

describe("Hub", () => {
  it("ignores a late catalog read when a push landed first", async () => {
    const transport = new FakeTransport();
    const hub = new Hub(transport, new FakeClock());
    hub.start();
    await tick();
    transport.sockets[0]!.handlers.message(pushSessions("pushed"));
    transport.pendingHttp[0]!(sessionsBytes("stale"));
    await tick();
    expect(hub.sessions.get().map((s) => s.name)).toEqual(["pushed"]);
  });

  it("drops events from a replaced socket", async () => {
    const transport = new FakeTransport();
    const clock = new FakeClock();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    const old = transport.sockets[0]!;
    old.handlers.closed("gone");
    expect(hub.status.get().kind).toBe("offline");
    clock.fire();
    await tick();
    old.handlers.message(pushSessions("ghost"));
    expect(hub.sessions.get()).toEqual([]);
    expect(hub.status.get().kind).toBe("connected");
  });

  it("resubscribes open terminals on reconnect", async () => {
    const transport = new FakeTransport();
    const clock = new FakeClock();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    hub.openTerminal("agent");
    transport.sockets[0]!.handlers.closed("gone");
    clock.fire();
    await tick();
    const kinds = transport.sockets[1]!.sent.map((b) => fromBinaryClient(b).payload.case);
    expect(kinds).toContain("sub");
  });

  it("reconnects on a desynchronized screen delta", async () => {
    const transport = new FakeTransport();
    const clock = new FakeClock();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    const { feed } = hub.openTerminal("agent");
    const socket = transport.sockets[0]!;
    socket.handlers.message(screenEvent("agent", 1n, ["a"]));
    expect(feed.live.get()?.lines).toEqual(["a"]);
    socket.handlers.message(screenEvent("agent", 3n, ["b"], 2n));
    expect(socket.closed).toBe(true);
    expect(hub.status.get().kind).toBe("offline");
  });
});

