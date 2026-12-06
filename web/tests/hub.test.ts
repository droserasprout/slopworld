import { create, toBinary } from "@bufbuild/protobuf";
import { describe, expect, it, vi } from "vitest";
import { Hub, type HubClock } from "../src/hub/hub";
import type { DaemonSocket, SocketHandlers, Transport } from "../src/transport/types";
import { EventSchema, fromBinaryClient, SessionsReplySchema } from "./support";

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
    for (const t of timers) t();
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
  toBinary(
    EventSchema,
    create(EventSchema, { payload: { case: "sessions", value: { sessions: names.map((name) => ({ name })) } } }),
  );
const screenEvent = (name: string, seq: bigint, lines: string[], baseSeq?: bigint) =>
  toBinary(
    EventSchema,
    create(EventSchema, {
      payload: { case: "screen", value: { name, seq, lines, baseSeq, deltaRows: baseSeq ? [0] : [] } },
    }),
  );
const tick = () => new Promise((r) => setTimeout(r, 0));

describe("Hub", () => {
  it("ignores a late catalog read when a push landed first", async () => {
    const transport = new FakeTransport();
    const hub = new Hub(transport, new FakeClock());
    hub.start();
    await tick();
    // A connect reads nothing (the snapshot push carries the catalog); an explicit read can still lose.
    expect(transport.pendingHttp.length).toBe(0);
    void hub.refreshSessions();
    transport.sockets[0]!.handlers.message(pushSessions("pushed"));
    transport.pendingHttp.at(-1)!(sessionsBytes("stale"));
    await tick();
    expect(hub.sessions.get().map((s) => s.name)).toEqual(["pushed"]);
  });

  it("hides another endpoint's sessions until its own catalog arrives", async () => {
    const transport = new FakeTransport();
    const clock = new FakeClock();
    let identity = 1;
    const connect = transport.connect.bind(transport);
    transport.connect = async (handlers) => ({ ...(await connect(handlers)), endpointIdentity: identity });
    const hub = new Hub(transport, clock);
    expect(hub.sessionsKnown.get()).toBe(false);
    hub.start();
    await tick();
    transport.sockets[0]!.handlers.message(pushSessions("first"));
    expect(hub.sessionsKnown.get()).toBe(true);

    // The same daemon again keeps its list while the new socket's catalog is on its way.
    transport.sockets[0]!.handlers.closed("gone");
    clock.fire();
    await tick();
    expect(hub.sessions.get().map((s) => s.name)).toEqual(["first"]);

    identity = 2;
    transport.sockets[1]!.handlers.closed("gone");
    clock.fire();
    await tick();
    expect(hub.sessions.get()).toEqual([]);
    expect(hub.sessionsKnown.get()).toBe(false);
    transport.sockets[2]!.handlers.message(pushSessions("second"));
    expect(hub.sessions.get().map((s) => s.name)).toEqual(["second"]);
    expect(hub.sessionsKnown.get()).toBe(true);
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

  it("subscribes an open terminal again when its session starts a new run", async () => {
    const transport = new FakeTransport();
    const hub = new Hub(transport, new FakeClock());
    hub.start();
    await tick();
    const { handlers, sent } = transport.sockets[0]!;
    const runs = (runId?: bigint) =>
      handlers.message(
        toBinary(
          EventSchema,
          create(EventSchema, {
            payload: {
              case: "sessions",
              value: { sessions: [{ name: "device", runtime: runId === undefined ? undefined : { runId } }] },
            },
          }),
        ),
      );
    const subs = () => sent.map((b) => fromBinaryClient(b).payload).filter((p) => p.case === "sub").length;
    runs(1n);
    hub.openTerminal("device");
    expect(subs()).toBe(1);
    runs(1n);
    expect(subs()).toBe(1);
    // The run exits while the tab stays open; the daemon retires its watchers.
    runs();
    expect(subs()).toBe(1);
    runs(2n);
    expect(subs()).toBe(2);
  });

  it("holds terminal input on a new socket until its session list names the run", async () => {
    const transport = new FakeTransport();
    const clock = new FakeClock();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    const runs = (socket: number, runId: bigint) =>
      transport.sockets[socket]!.handlers.message(
        toBinary(
          EventSchema,
          create(EventSchema, {
            payload: { case: "sessions", value: { sessions: [{ name: "shell", runtime: { runId } }] } },
          }),
        ),
      );
    runs(0, 3n);
    const { feed } = hub.openTerminal("shell");
    // A restarted daemon numbers the surviving run afresh.
    transport.sockets[0]!.handlers.closed("restart");
    clock.fire();
    await tick();
    const input = () =>
      transport.sockets[1]!.sent.map((b) => fromBinaryClient(b).payload).filter(
        (p) => p.case === "keys" || p.case === "paste",
      );
    expect(feed.keys(["e"], true)).toBe(true);
    feed.paste("cho");
    expect(input()).toEqual([]);
    runs(1, 0n);
    expect(input().map((p) => [p.case, p.value.runId])).toEqual([
      ["keys", 0n],
      ["paste", 0n],
    ]);
    feed.keys(["!"], true);
    expect(input().at(-1)?.value.runId).toBe(0n);
  });

  it("subscribes once on a new socket whose first session list renumbers the run", async () => {
    const transport = new FakeTransport();
    const clock = new FakeClock();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    const runs = (socket: number, runId: bigint) =>
      transport.sockets[socket]!.handlers.message(
        toBinary(
          EventSchema,
          create(EventSchema, {
            payload: { case: "sessions", value: { sessions: [{ name: "shell", runtime: { runId } }] } },
          }),
        ),
      );
    runs(0, 3n);
    hub.openTerminal("shell");
    transport.sockets[0]!.handlers.closed("restart");
    clock.fire();
    await tick();
    const subs = () =>
      transport.sockets[1]!.sent.map((b) => fromBinaryClient(b).payload).filter((p) => p.case === "sub").length;
    expect(subs()).toBe(1);
    // The connect-time subscription already follows the restarted daemon's run.
    runs(1, 0n);
    expect(subs()).toBe(1);
    // A run that starts later still needs its own subscription.
    runs(1, 1n);
    expect(subs()).toBe(2);
  });

  it("counts held input lost with a socket that closed before its session list", async () => {
    const transport = new FakeTransport();
    const clock = new FakeClock();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    const { feed } = hub.openTerminal("shell");
    expect(feed.keys(["héllo"], true)).toBe(true);
    expect(feed.keys(["Enter"], false)).toBe(true);
    feed.paste("ignored");
    expect(feed.lostKeystrokes.get()).toBe(0);
    transport.sockets[0]!.handlers.closed("gone");
    expect(feed.lostKeystrokes.get()).toBe(6);
    // Nothing held survives into the next socket.
    clock.fire();
    await tick();
    transport.sockets[1]!.handlers.message(pushSessions("shell"));
    const input = transport.sockets[1]!.sent.map((b) => fromBinaryClient(b).payload.case);
    expect(input).not.toContain("keys");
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

  it("writes an OSC clipboard event only for the open terminal's current run", async () => {
    const transport = new FakeTransport();
    const hub = new Hub(transport, new FakeClock());
    const writeText = vi.fn(async (_text: string) => undefined);
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    try {
      hub.start();
      await tick();
      const { handlers } = transport.sockets[0]!;
      const push = (payload: Parameters<typeof create<typeof EventSchema>>[1]) => {
        handlers.message(toBinary(EventSchema, create(EventSchema, payload)));
      };
      push({ payload: { case: "sessions", value: { sessions: [{ name: "agent", runtime: { runId: 2n } }] } } });
      const terminal = hub.openTerminal("agent");
      const clip = (runId: bigint, text: string) =>
        push({ payload: { case: "clipboard", value: { name: "agent", runId, text } } });
      clip(1n, "old");
      clip(2n, "active");
      terminal.release();
      clip(2n, "closed");
      expect(writeText.mock.calls).toEqual([["active"]]);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("treats run 0 as a real run for images and OSC clipboard writes", async () => {
    const transport = new FakeTransport();
    const hub = new Hub(transport, new FakeClock());
    const writeText = vi.fn(async (_text: string) => undefined);
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    try {
      hub.start();
      await tick();
      const socket = transport.sockets[0]!;
      const push = (payload: Parameters<typeof create<typeof EventSchema>>[1]) => {
        socket.handlers.message(toBinary(EventSchema, create(EventSchema, payload)));
      };
      // A session the daemon started first, or adopted after a restart, is on run 0.
      push({ payload: { case: "sessions", value: { sessions: [{ name: "agent", runtime: { runId: 0n } }] } } });
      const { feed } = hub.openTerminal("agent");
      expect(feed.runId).toBe(0n);
      feed.pasteImage(new Uint8Array([137, 80, 78, 71]));
      const sent = fromBinaryClient(socket.sent.at(-1)!).payload;
      expect(sent.case).toBe("paste");
      expect(sent.case === "paste" && sent.value.runId).toBe(0n);
      push({ payload: { case: "clipboard", value: { name: "agent", runId: 0n, text: "copied" } } });
      await tick();
      expect(writeText.mock.calls).toEqual([["copied"]]);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("returns an open terminal to live when the library sends a paste prompt", async () => {
    const transport = new FakeTransport();
    const hub = new Hub(transport, new FakeClock());
    hub.start();
    await tick();
    const socket = transport.sockets[0]!;
    const { feed } = hub.openTerminal("agent");
    socket.handlers.message(
      toBinary(
        EventSchema,
        create(EventSchema, {
          payload: { case: "screen", value: { name: "agent", seq: 1n, lines: ["a"], history: 10 } },
        }),
      ),
    );
    feed.scrollBy(2);
    expect(feed.historyOff).toBe(2);
    expect(hub.send({ case: "pastePrompt", value: { name: "agent", prompt: "stored" } })).toBe(true);
    expect(feed.historyOff).toBe(0);
    expect(fromBinaryClient(socket.sent.at(-1)!).payload.case).toBe("pastePrompt");
  });
});
