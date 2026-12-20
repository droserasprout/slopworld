import { create, toBinary } from "@bufbuild/protobuf";
import { describe, expect, it, vi } from "vitest";
import { Hub, type HubClock } from "../src/hub/hub";
import { ManualLiveness } from "../src/hub/liveness";
import { listenerErrors } from "../src/hub/value";
import { ManualVisibility } from "../src/platform/pageVisibility";
import { HealthSchema } from "../src/protocol/gen/slopworld_pb";
import { PairingRequired } from "../src/transport/pairing";
import type { DaemonSocket, SocketHandlers, Transport } from "../src/transport/types";
import { EventSchema, fromBinaryClient, SessionsReplySchema } from "./support";

class FakeClock implements HubClock {
  #id = 0;
  readonly timers = new Map<number, { callback: () => void; ms: number }>();
  setTimeout(callback: () => void, ms: number): unknown {
    this.timers.set(++this.#id, { callback, ms });
    return this.#id;
  }
  clearTimeout(handle: unknown): void {
    this.timers.delete(handle as number);
  }
  get delays(): number[] {
    return [...this.timers.values()].map((timer) => timer.ms);
  }
  fire(): void {
    const timers = [...this.timers.values()];
    this.timers.clear();
    for (const timer of timers) timer.callback();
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
    const subs = transport.sockets[1]!.sent.map((b) => fromBinaryClient(b).payload).filter((p) => p.case === "sub");
    expect(subs.map((p) => p.value.name)).toEqual(["agent"]);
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

  it("applies a title delta to listed titles alone, leaving the catalog and its rows untouched", async () => {
    const transport = new FakeTransport();
    const hub = new Hub(transport, new FakeClock());
    hub.start();
    await tick();
    const { handlers } = transport.sockets[0]!;
    const push = (payload: Parameters<typeof create<typeof EventSchema>>[1]) => {
      handlers.message(toBinary(EventSchema, create(EventSchema, payload)));
    };
    push({
      payload: {
        case: "sessions",
        value: {
          sessions: [
            { name: "agent", runtime: { runId: 2n, title: "⠋ Working" } },
            { name: "other", runtime: { runId: 5n, title: "idle" } },
          ],
        },
      },
    });
    const catalog = hub.sessions.get();
    let catalogs = 0;
    let titleChanges = 0;
    hub.sessions.subscribe(() => catalogs++);
    hub.listedTitles.subscribe(() => titleChanges++);
    const titles = (...titles: { name: string; runId: bigint; title: string }[]) =>
      push({ payload: { case: "sessionTitles", value: { titles } } });

    titles({ name: "agent", runId: 2n, title: "⠙ Working" });
    // Another run's title and an unlisted name are stale: they change nothing.
    titles({ name: "other", runId: 4n, title: "old run" }, { name: "gone", runId: 1n, title: "x" });
    expect(hub.listedTitles.get()).toEqual(
      new Map([
        ["agent", "⠙ Working"],
        ["other", "idle"],
      ]),
    );
    expect(titleChanges).toBe(1);
    expect(catalogs).toBe(0);
    expect(hub.sessions.get()).toBe(catalog);

    // The next catalog carries every title again.
    push({
      payload: { case: "sessions", value: { sessions: [{ name: "agent", runtime: { runId: 2n, title: "done" } }] } },
    });
    expect(hub.listedTitles.get()).toEqual(new Map([["agent", "done"]]));
  });

  it("keeps a title delta that lands while an older catalog read is in flight", async () => {
    const transport = new FakeTransport();
    const hub = new Hub(transport, new FakeClock());
    hub.start();
    await tick();
    const { handlers } = transport.sockets[0]!;
    const push = (payload: Parameters<typeof create<typeof EventSchema>>[1]) => {
      handlers.message(toBinary(EventSchema, create(EventSchema, payload)));
    };
    push({
      payload: { case: "sessions", value: { sessions: [{ name: "agent", runtime: { runId: 2n, title: "A" } }] } },
    });
    void hub.refreshSessions();
    // The read saw A; the final title B arrives before its reply, and no list follows.
    push({ payload: { case: "sessionTitles", value: { titles: [{ name: "agent", runId: 2n, title: "B" }] } } });
    const reply = (runId: bigint) =>
      toBinary(
        SessionsReplySchema,
        create(SessionsReplySchema, { sessions: [{ name: "agent", label: "edited", runtime: { runId, title: "A" } }] }),
      );
    transport.pendingHttp.at(-1)!(reply(2n));
    await tick();
    expect(hub.sessions.get()[0]?.label).toBe("edited");
    expect(hub.listedTitles.get()).toEqual(new Map([["agent", "B"]]));

    // A delta for another run, or one older than the read, yields to the read's title.
    void hub.refreshSessions();
    transport.pendingHttp.at(-1)!(reply(3n));
    await tick();
    expect(hub.listedTitles.get()).toEqual(new Map([["agent", "A"]]));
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
      terminal.feed.keys(["y"], false);
      clip(1n, "old");
      clip(2n, "active");
      terminal.release();
      clip(2n, "closed");
      expect(writeText.mock.calls).toEqual([["active"]]);
      expect(hub.clipboardRequest.get()).toBeNull();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("holds an OSC clipboard write that no recent input explains until the user accepts it", async () => {
    const transport = new FakeTransport();
    const clock = new FakeClock();
    const hub = new Hub(transport, clock);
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
      const { feed } = hub.openTerminal("agent");
      const clip = (text: string) =>
        push({ payload: { case: "clipboard", value: { name: "agent", runId: 2n, text } } });

      clip("unasked");
      expect(writeText).not.toHaveBeenCalled();
      expect(hub.clipboardRequest.get()).toMatchObject({ name: "agent", text: "unasked" });
      await hub.clipboardRequest.get()!.accept();
      expect(writeText.mock.calls).toEqual([["unasked"]]);

      // Input opens the grace period; once it runs out, writes wait again.
      feed.keys(["y"], false);
      clip("yanked");
      expect(writeText.mock.calls).toEqual([["unasked"], ["yanked"]]);
      for (const timer of [...clock.timers.values()]) if (timer.ms === 5000) timer.callback();
      clip("late");
      expect(writeText).toHaveBeenCalledTimes(2);
      expect(hub.clipboardRequest.get()).toMatchObject({ text: "late" });

      // A request outlived by its run does nothing.
      const stale = hub.clipboardRequest.get()!;
      push({ payload: { case: "sessions", value: { sessions: [{ name: "agent", runtime: { runId: 3n } }] } } });
      await stale.accept();
      expect(writeText).toHaveBeenCalledTimes(2);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("offers the Copy prompt when the browser refuses a quick OSC clipboard write", async () => {
    const transport = new FakeTransport();
    const hub = new Hub(transport, new FakeClock());
    // WebKit refuses a write that no user gesture is handling, such as one from a socket message.
    const writeText = vi.fn<Clipboard["writeText"]>(async () => {
      throw new DOMException("not allowed", "NotAllowedError");
    });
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
      terminal.feed.keys(["y"], false);
      push({ payload: { case: "clipboard", value: { name: "agent", runId: 2n, text: "yanked" } } });
      expect(writeText.mock.calls).toEqual([["yanked"]]);
      await tick();
      const request = hub.clipboardRequest.get();
      expect(request).toMatchObject({ name: "agent", text: "yanked" });

      // The prompt's click retries, and a failure there reaches its caller.
      writeText.mockResolvedValueOnce(undefined);
      await request!.accept();
      expect(writeText.mock.calls).toEqual([["yanked"], ["yanked"]]);
      await expect(request!.accept()).rejects.toThrow("not allowed");

      // A refusal for a run that has since closed offers nothing.
      hub.clipboardRequest.set(null);
      push({ payload: { case: "clipboard", value: { name: "agent", runId: 2n, text: "late" } } });
      terminal.release();
      await tick();
      expect(hub.clipboardRequest.get()).toBeNull();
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

type EventInit = Parameters<typeof create<typeof EventSchema>>[1];
const event = (payload: EventInit) => toBinary(EventSchema, create(EventSchema, payload));
const runs = (name: string, runId: bigint) =>
  event({ payload: { case: "sessions", value: { sessions: [{ name, runtime: { runId } }] } } });

describe("Hub row-delta baselines", () => {
  it("keeps decoding a delta already in flight when a pane closes and reopens", async () => {
    const transport = new FakeTransport();
    const hub = new Hub(transport, new FakeClock());
    hub.start();
    await tick();
    const socket = transport.sockets[0]!;
    const first = hub.openTerminal("s");
    socket.handlers.message(screenEvent("s", 1n, ["a"]));
    socket.handlers.message(screenEvent("s", 2n, ["b"], 1n));
    // A pane move releases and reopens in one tick; the daemon sent 3 before it saw either.
    first.release();
    const { feed } = hub.openTerminal("s");
    socket.handlers.message(screenEvent("s", 3n, ["c"], 2n));
    expect(socket.closed).toBe(false);
    expect(feed.live.get()?.lines).toEqual(["c"]);
  });

  it("keeps the baseline of a terminal no pane shows", async () => {
    const transport = new FakeTransport();
    const hub = new Hub(transport, new FakeClock());
    hub.start();
    await tick();
    const socket = transport.sockets[0]!;
    hub.openTerminal("s").release();
    socket.handlers.message(screenEvent("s", 1n, ["a"]));
    const { feed } = hub.openTerminal("s");
    socket.handlers.message(screenEvent("s", 2n, ["b"], 1n));
    expect(socket.closed).toBe(false);
    expect(feed.live.get()?.lines).toEqual(["b"]);
  });

  it("decodes a delta for a new run that the daemon sent before the new subscription", async () => {
    const transport = new FakeTransport();
    const hub = new Hub(transport, new FakeClock());
    hub.start();
    await tick();
    const socket = transport.sockets[0]!;
    socket.handlers.message(runs("s", 1n));
    const { feed } = hub.openTerminal("s");
    socket.handlers.message(screenEvent("s", 1n, ["a"]));
    socket.handlers.message(runs("s", 2n));
    socket.handlers.message(screenEvent("s", 2n, ["b"], 1n));
    expect(socket.closed).toBe(false);
    expect(feed.live.get()?.lines).toEqual(["b"]);
  });
});

describe("Hub row-delta baseline pruning", () => {
  it("forgets the baseline of an unshown session the catalog no longer lists", async () => {
    const transport = new FakeTransport();
    const hub = new Hub(transport, new FakeClock());
    hub.start();
    await tick();
    const socket = transport.sockets[0]!;
    socket.handlers.message(pushSessions("s"));
    hub.openTerminal("s").release();
    socket.handlers.message(screenEvent("s", 1n, ["a"]));
    socket.handlers.message(pushSessions("t"));
    // No delta can follow a retired session; one that did would find no baseline.
    socket.handlers.message(screenEvent("s", 2n, ["b"], 1n));
    expect(socket.closed).toBe(true);
  });

  it("keeps the baseline of a subscribed terminal a stale catalog read omits", async () => {
    const transport = new FakeTransport();
    const hub = new Hub(transport, new FakeClock());
    hub.start();
    await tick();
    const socket = transport.sockets[0]!;
    void hub.refreshSessions();
    const { feed } = hub.openTerminal("s");
    socket.handlers.message(screenEvent("s", 1n, ["a"]));
    transport.pendingHttp.at(-1)!(sessionsBytes("t"));
    await tick();
    socket.handlers.message(screenEvent("s", 2n, ["b"], 1n));
    expect(socket.closed).toBe(false);
    expect(feed.live.get()?.lines).toEqual(["b"]);
  });
});

describe("Hub terminal visibility", () => {
  const subscriptions = (sent: Uint8Array[]) =>
    sent
      .map((b) => fromBinaryClient(b).payload)
      .filter((p) => p.case === "sub" || p.case === "unsub")
      .map((p) => `${p.case}:${(p.value as { name: string }).name}`);

  it("subscribes only the shown tab of a group and follows tab switches", async () => {
    const transport = new FakeTransport();
    const hub = new Hub(transport, new FakeClock(), new ManualVisibility());
    hub.start();
    await tick();
    const socket = transport.sockets[0]!;
    const a = hub.openTerminal("a", true);
    const b = hub.openTerminal("b", false);
    expect(subscriptions(socket.sent)).toEqual(["sub:a"]);
    a.show(false);
    b.show(true);
    expect(subscriptions(socket.sent)).toEqual(["sub:a", "unsub:a", "sub:b"]);
    b.show(true);
    a.show(false);
    expect(subscriptions(socket.sent)).toEqual(["sub:a", "unsub:a", "sub:b"]);
    a.release();
    b.release();
    expect(subscriptions(socket.sent)).toEqual(["sub:a", "unsub:a", "sub:b", "unsub:b"]);
  });

  it("keeps a feed subscribed while any of its panes shows it", async () => {
    const transport = new FakeTransport();
    const hub = new Hub(transport, new FakeClock(), new ManualVisibility());
    hub.start();
    await tick();
    const socket = transport.sockets[0]!;
    const first = hub.openTerminal("s", true);
    const second = hub.openTerminal("s", true);
    first.show(false);
    expect(subscriptions(socket.sent)).toEqual(["sub:s"]);
    second.release();
    expect(subscriptions(socket.sent)).toEqual(["sub:s", "unsub:s"]);
    first.show(true);
    expect(subscriptions(socket.sent)).toEqual(["sub:s", "unsub:s", "sub:s"]);
  });

  it("unsubscribes every terminal while the page is hidden and keeps the last screen", async () => {
    const transport = new FakeTransport();
    const page = new ManualVisibility();
    const hub = new Hub(transport, new FakeClock(), page);
    hub.start();
    await tick();
    const socket = transport.sockets[0]!;
    const { feed } = hub.openTerminal("a");
    hub.openTerminal("b");
    socket.handlers.message(screenEvent("a", 1n, ["x"]));
    page.set(true);
    expect(subscriptions(socket.sent)).toEqual(["sub:a", "sub:b", "unsub:a", "unsub:b"]);
    expect(feed.live.get()?.lines).toEqual(["x"]);
    socket.handlers.message(screenEvent("a", 2n, ["y"], 1n));
    expect(socket.closed).toBe(false);
    page.set(false);
    expect(subscriptions(socket.sent)).toEqual(["sub:a", "sub:b", "unsub:a", "unsub:b", "sub:a", "sub:b"]);
  });

  it("subscribes only shown terminals on a new socket or a new run", async () => {
    const transport = new FakeTransport();
    const clock = new FakeClock();
    const hub = new Hub(transport, clock, new ManualVisibility());
    hub.start();
    await tick();
    hub.openTerminal("shown");
    hub.openTerminal("hidden", false);
    transport.sockets[0]!.handlers.closed("gone");
    clock.fire();
    await tick();
    const socket = transport.sockets[1]!;
    expect(subscriptions(socket.sent)).toEqual(["sub:shown"]);
    socket.handlers.message(runs("hidden", 1n));
    socket.handlers.message(runs("hidden", 2n));
    expect(subscriptions(socket.sent)).toEqual(["sub:shown"]);
  });
});

describe("Hub connection lifecycle", () => {
  it("acknowledges every handled message, early ones included, to a daemon that paces frames", async () => {
    const transport = new FakeTransport();
    const connect = transport.connect.bind(transport);
    transport.connect = async (handlers) => {
      const socket = await connect(handlers);
      handlers.message(event({ payload: { case: "capabilities", value: { frameAcks: true } } }));
      handlers.message(runs("shell", 0n));
      return socket;
    };
    const hub = new Hub(transport, new FakeClock());
    hub.start();
    await tick();
    const socket = transport.sockets[0]!;
    socket.handlers.message(screenEvent("shell", 1n, ["a"]));
    const acks = socket.sent
      .map((bytes) => fromBinaryClient(bytes).payload)
      .flatMap((payload) => (payload.case === "ack" ? [payload.value.messages] : []));
    expect(acks).toEqual([1n, 2n, 3n]);
  });

  it("sends no acknowledgements to a daemon without frame pacing", async () => {
    const transport = new FakeTransport();
    const hub = new Hub(transport, new FakeClock());
    hub.start();
    await tick();
    const socket = transport.sockets[0]!;
    socket.handlers.message(event({ payload: { case: "capabilities", value: {} } }));
    socket.handlers.message(runs("shell", 0n));
    expect(socket.sent.map((bytes) => fromBinaryClient(bytes).payload.case)).not.toContain("ack");
  });

  it("replays messages a transport delivers before its connect resolves", async () => {
    const transport = new FakeTransport();
    const connect = transport.connect.bind(transport);
    transport.connect = async (handlers) => {
      const socket = await connect(handlers);
      // The Tauri channel can deliver the snapshot before the invoke reply.
      handlers.message(event({ payload: { case: "capabilities", value: {} } }));
      handlers.message(runs("shell", 0n));
      return socket;
    };
    const hub = new Hub(transport, new FakeClock());
    hub.start();
    await tick();
    expect(hub.capabilities.get()).not.toBeNull();
    expect(hub.sessionsKnown.get()).toBe(true);
    expect(hub.sessions.get().map((s) => s.name)).toEqual(["shell"]);
    const { feed } = hub.openTerminal("shell");
    feed.keys(["x"], true);
    const sent = transport.sockets[0]!.sent.map((b) => fromBinaryClient(b).payload.case);
    expect(sent).toContain("keys");
  });

  it("never publishes early messages of a superseded attempt", async () => {
    const transport = new FakeTransport();
    let open!: () => void;
    const connect = transport.connect.bind(transport);
    transport.connect = (handlers) =>
      new Promise((resolve) => {
        handlers.message(runs("ghost", 0n));
        open = () => void connect(handlers).then(resolve);
      });
    const hub = new Hub(transport, new FakeClock());
    hub.start();
    hub.stop();
    open();
    await tick();
    expect(hub.sessions.get()).toEqual([]);
    expect(transport.sockets[0]!.closed).toBe(true);
  });

  it("backs off protocol-error reconnects until a connection stays up", async () => {
    const transport = new FakeTransport();
    const clock = new FakeClock();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    clock.fire();
    const delays: number[] = [];
    for (let i = 0; i < 4; i++) {
      transport.sockets.at(-1)!.handlers.message(new Uint8Array([0xff, 0xff, 0xff]));
      const status = hub.status.get();
      delays.push(status.kind === "offline" ? status.retryInMs : -1);
      clock.fire();
      await tick();
    }
    expect(delays).toEqual([0, 500, 1000, 2000]);
  });

  it("reconnects at once from the palette while waiting to retry", async () => {
    const transport = new FakeTransport();
    const hub = new Hub(transport, new FakeClock());
    hub.start();
    await tick();
    transport.sockets[0]!.handlers.closed("gone");
    expect(hub.status.get().kind).toBe("offline");
    hub.reconnect("requested from the palette");
    await tick();
    expect(transport.sockets.length).toBe(2);
    expect(hub.status.get().kind).toBe("connected");
  });

  it("finishes the catalog transition when a subscriber throws", async () => {
    const report = listenerErrors.report;
    const errors: unknown[] = [];
    listenerErrors.report = (error) => errors.push(error);
    try {
      const transport = new FakeTransport();
      const hub = new Hub(transport, new FakeClock());
      hub.start();
      await tick();
      hub.sessions.subscribe(() => {
        throw new Error("view failed");
      });
      const seen: string[][] = [];
      hub.sessions.subscribe((sessions) => seen.push(sessions.map((s) => s.name)));
      const { feed } = hub.openTerminal("shell");
      feed.keys(["x"], true);
      transport.sockets[0]!.handlers.message(runs("shell", 0n));
      expect(hub.sessionsKnown.get()).toBe(true);
      expect(seen).toEqual([["shell"]]);
      const sent = transport.sockets[0]!.sent.map((b) => fromBinaryClient(b).payload.case);
      expect(sent).toContain("keys");
      expect(errors).toHaveLength(1);
    } finally {
      listenerErrors.report = report;
    }
  });

  it("forgets another endpoint's last screens", async () => {
    const transport = new FakeTransport();
    const clock = new FakeClock();
    let identity = 1;
    const connect = transport.connect.bind(transport);
    transport.connect = async (handlers) => ({ ...(await connect(handlers)), endpointIdentity: identity });
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    const terminal = hub.openTerminal("s");
    transport.sockets[0]!.handlers.message(screenEvent("s", 1n, ["a"]));
    terminal.release();
    expect(hub.lastFrame("s")).toBeDefined();
    identity = 2;
    transport.sockets[0]!.handlers.closed("endpoint changed");
    clock.fire();
    await tick();
    expect(hub.lastFrame("s")).toBeUndefined();
  });

  it("forgets the last screen of a session the catalog no longer lists (TerminalSessionCaches.Prune)", async () => {
    const transport = new FakeTransport();
    const hub = new Hub(transport, new FakeClock());
    hub.start();
    await tick();
    const catalog = (...names: string[]) =>
      transport.sockets[0]!.handlers.message(
        toBinary(
          EventSchema,
          create(EventSchema, { payload: { case: "sessions", value: { sessions: names.map((name) => ({ name })) } } }),
        ),
      );
    catalog("s");
    const terminal = hub.openTerminal("s");
    transport.sockets[0]!.handlers.message(screenEvent("s", 1n, ["old screen"]));
    terminal.release();
    catalog("s", "t");
    expect(hub.lastFrame("s")).toBeDefined();
    catalog("t");
    expect(hub.lastFrame("s")).toBeUndefined();
    hub.stop();
  });
});

describe("Hub held input", () => {
  it("drops an image upload whose run is not current, and retargets typing", async () => {
    const transport = new FakeTransport();
    const clock = new FakeClock();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    transport.sockets[0]!.handlers.message(runs("agent", 3n));
    const { feed } = hub.openTerminal("agent");
    transport.sockets[0]!.handlers.closed("gone");
    clock.fire();
    await tick();
    feed.pasteImage(new Uint8Array([137, 80, 78, 71]));
    feed.keys(["y"], true);
    transport.sockets[1]!.handlers.message(runs("agent", 4n));
    const input = transport.sockets[1]!.sent.map((b) => fromBinaryClient(b).payload).filter(
      (p) => p.case === "keys" || p.case === "paste",
    );
    expect(input.map((p) => [p.case, p.value.runId])).toEqual([["keys", 4n]]);
  });

  it("sends a held image upload when its run is still current", async () => {
    const transport = new FakeTransport();
    const clock = new FakeClock();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    transport.sockets[0]!.handlers.message(runs("agent", 3n));
    const { feed } = hub.openTerminal("agent");
    transport.sockets[0]!.handlers.closed("gone");
    clock.fire();
    await tick();
    feed.pasteImage(new Uint8Array([137, 80, 78, 71]));
    transport.sockets[1]!.handlers.message(runs("agent", 3n));
    const pastes = transport.sockets[1]!.sent.map((b) => fromBinaryClient(b).payload).filter((p) => p.case === "paste");
    expect(pastes.map((p) => p.value.runId)).toEqual([3n]);
  });
});

describe("Hub history budget", () => {
  const scrolls = (sent: Uint8Array[]) =>
    sent.flatMap((b) => {
      const payload = fromBinaryClient(b).payload;
      return payload.case === "scroll" ? [payload.value] : [];
    });
  const live = (name: string) =>
    event({
      payload: {
        case: "screen",
        value: { name, seq: 1n, cols: 20, rows: 4, history: 50, lines: ["a", "b", "c", "d"] },
      },
    });
  const capture = ({ name, off, requestId }: ReturnType<typeof scrolls>[number]) =>
    event({
      payload: {
        case: "screen",
        value: { name, seq: 1n, cols: 20, rows: 4, history: 50, off, requestId, lines: ["0", "1", "2", "3"] },
      },
    });

  it("keeps the socket's captures within the daemon's queue and hands freed slots on", async () => {
    const transport = new FakeTransport();
    const hub = new Hub(transport, new FakeClock());
    hub.start();
    await tick();
    const socket = transport.sockets[0]!;
    const names = ["a", "b", "c", "d", "e"];
    for (const name of names) hub.openTerminal(name);
    for (const name of names) socket.handlers.message(live(name));
    expect(scrolls(socket.sent).map((s) => s.name)).toEqual(["a", "b", "c", "d"]);
    socket.handlers.message(capture(scrolls(socket.sent)[0]!));
    expect(scrolls(socket.sent).map((s) => s.name)).toEqual(["a", "b", "c", "d", "e"]);
  });

  it.each(["tab", "page"])(
    "suspends captures while the %s is hidden and resumes at the same position",
    async (scope) => {
      const transport = new FakeTransport();
      const clock = new FakeClock();
      const page = new ManualVisibility();
      const hub = new Hub(transport, clock, page);
      hub.start();
      await tick();
      const socket = transport.sockets[0]!;
      const a = hub.openTerminal("a");
      const b = hub.openTerminal("b");
      const aRequests = () => scrolls(socket.sent).filter(({ name }) => name === "a");
      const bRequests = () => scrolls(socket.sent).filter(({ name }) => name === "b");
      const show = (shown: boolean) => (scope === "tab" ? a.show(shown) : page.set(!shown));
      socket.handlers.message(live("a"));
      a.feed.scrollTo(20);
      expect(aRequests()).toHaveLength(3);
      show(false);
      expect(socket.sent.map((bytes) => fromBinaryClient(bytes).payload)).toContainEqual({
        case: "unsub",
        value: expect.objectContaining({ name: "a" }),
      });

      socket.handlers.message(live("b"));
      b.feed.scrollTo(20);
      if (scope === "tab") expect(bRequests()).toHaveLength(1);
      b.feed.followLive();
      socket.handlers.message(capture(aRequests()[0]!));
      expect(aRequests()).toHaveLength(3);
      b.feed.scrollTo(20);
      expect(bRequests()).toHaveLength(scope === "tab" ? 2 : 0);
      clock.fire();
      expect(aRequests()).toHaveLength(3);
      expect(a.feed.position).toBe(20);

      show(true);
      expect(aRequests().length).toBeGreaterThan(3);
      expect(a.feed.position).toBe(20);
    },
  );
});

describe("Hub connection failures", () => {
  it("stop while offline cancels the retry and stays stopped after the clock fires", async () => {
    const transport = new FakeTransport();
    const clock = new FakeClock();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    transport.sockets[0]!.handlers.closed("gone");
    expect(clock.timers.size).toBe(1);
    hub.stop();
    expect(clock.timers.size).toBe(0);
    clock.fire();
    await tick();
    expect(transport.sockets.length).toBe(1);
    expect(hub.status.get().kind).toBe("stopped");
  });

  it("a connect that resolves after stop is closed and never published", async () => {
    const transport = new FakeTransport();
    const connect = transport.connect.bind(transport);
    let open!: () => void;
    const gate = new Promise<void>((resolve) => (open = resolve));
    transport.connect = async (handlers) => {
      await gate;
      return connect(handlers);
    };
    const hub = new Hub(transport, new FakeClock());
    const connected = vi.fn();
    hub.onConnected(connected);
    hub.start();
    hub.openTerminal("agent");
    hub.stop();
    open();
    await tick();
    expect(transport.sockets[0]!.closed).toBe(true);
    expect(transport.sockets[0]!.sent).toEqual([]);
    expect(hub.connected).toBe(false);
    expect(hub.status.get().kind).toBe("stopped");
    expect(connected).not.toHaveBeenCalled();
  });

  it("a late close from a socket replaced by reconnect() leaves the new connection connected", async () => {
    const transport = new FakeTransport();
    const clock = new FakeClock();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    hub.reconnect("protocol error");
    expect(transport.sockets[0]!.closed).toBe(true);
    expect(clock.delays).toEqual([0]);
    clock.fire();
    await tick();
    expect(hub.status.get().kind).toBe("connected");
    // A browser socket reports its close after close(); by then it is replaced.
    transport.sockets[0]!.handlers.closed("closed by client");
    expect(hub.status.get().kind).toBe("connected");
    expect(hub.connected).toBe(true);
    expect(transport.sockets[1]!.closed).toBe(false);
    clock.fire();
    expect(transport.sockets).toHaveLength(2);
    expect(hub.status.get().kind).toBe("connected");
  });

  it("a rejected connect goes offline with growing backoff capped at 5 s and resets the attempt count after success", async () => {
    const transport = new FakeTransport();
    const connect = transport.connect.bind(transport);
    let failures = 6;
    transport.connect = async (handlers) => {
      if (failures-- > 0) throw new Error("refused");
      return connect(handlers);
    };
    const clock = new FakeClock();
    const hub = new Hub(transport, clock);
    hub.start();
    const delays: number[] = [];
    for (let i = 0; i < 6; i++) {
      await tick();
      expect(hub.status.get()).toMatchObject({ kind: "offline", reason: "refused" });
      delays.push(...clock.delays);
      clock.fire();
    }
    expect(delays).toEqual([500, 1000, 2000, 4000, 5000, 5000]);
    await tick();
    expect(hub.status.get().kind).toBe("connected");
    clock.fire();
    transport.sockets[0]!.handlers.closed("gone");
    expect(hub.status.get()).toMatchObject({ kind: "offline", retryInMs: 500 });
  });

  it("waits unpaired without retrying when the daemon no longer admits the browser, and reconnects once paired", async () => {
    const transport = new FakeTransport();
    const connect = transport.connect.bind(transport);
    let paired = true;
    transport.connect = async (handlers) => {
      if (!paired) throw new PairingRequired("proof-missing");
      return connect(handlers);
    };
    const clock = new FakeClock();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    clock.fire();
    expect(hub.status.get().kind).toBe("connected");

    // The lease ends: the socket closes, and the retry meets a 401.
    paired = false;
    transport.sockets[0]!.handlers.closed("lease ended");
    expect(hub.status.get().kind).toBe("offline");
    clock.fire();
    await tick();
    expect(hub.status.get()).toEqual({ kind: "unpaired", end: "proof-missing" });
    expect(clock.delays).toEqual([]);
    expect(hub.connected).toBe(false);

    // Reconnect before pairing again comes back to the same prompt.
    hub.reconnect("retry");
    await tick();
    expect(hub.status.get()).toEqual({ kind: "unpaired", end: "proof-missing" });

    paired = true;
    hub.reconnect("paired again");
    expect(hub.status.get().kind).toBe("connecting");
    await tick();
    expect(hub.status.get().kind).toBe("connected");
    expect(transport.sockets.length).toBe(2);
  });

  it("stop while unpaired stays stopped, and a stale unpaired result does not replace a newer attempt", async () => {
    const transport = new FakeTransport();
    let refuse: (() => void) | undefined;
    transport.connect = () =>
      new Promise((_resolve, reject) => {
        refuse = () => reject(new PairingRequired("session-ended"));
      });
    const hub = new Hub(transport, new FakeClock());
    hub.start();
    hub.stop();
    refuse!();
    await tick();
    expect(hub.status.get().kind).toBe("stopped");
  });

  it("a health read from a replaced connection does not publish", async () => {
    const transport = new FakeTransport();
    const reads: { resolve: (bytes: Uint8Array) => void; reject: (error: Error) => void }[] = [];
    transport.http = (_method, path) =>
      path === "/api/health"
        ? new Promise((resolve, reject) => reads.push({ resolve, reject }))
        : Promise.reject(new Error("unavailable"));
    const clock = new FakeClock();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    expect(reads.length).toBe(1);
    transport.sockets[0]!.handlers.closed("gone");
    clock.fire();
    await tick();
    reads[0]!.resolve(toBinary(HealthSchema, create(HealthSchema, { version: "stale" })));
    await tick();
    expect(hub.health.get()).toBeNull();
    transport.sockets[1]!.handlers.closed("gone");
    clock.fire();
    await tick();
    reads[1]!.reject(new Error("old failure"));
    await tick();
    reads[2]!.resolve(toBinary(HealthSchema, create(HealthSchema, { version: "current" })));
    await tick();
    expect(hub.health.get()?.version).toBe("current");
  });

  it("an anchor saved on an old generation is not restored when the terminal reopens", async () => {
    const transport = new FakeTransport();
    const clock = new FakeClock();
    const hub = new Hub(transport, clock);
    hub.start();
    await tick();
    const frame = (socket: number) =>
      transport.sockets[socket]!.handlers.message(
        toBinary(
          EventSchema,
          create(EventSchema, {
            payload: { case: "screen", value: { name: "agent", seq: 1n, lines: ["a", "b"], history: 10 } },
          }),
        ),
      );
    const readAndClose = (socket: number) => {
      const { feed, release } = hub.openTerminal("agent");
      frame(socket);
      feed.scrollBy(3);
      expect(feed.historyOff).toBe(3);
      release();
    };

    readAndClose(0);
    const same = hub.openTerminal("agent");
    frame(0);
    expect(same.feed.historyOff).toBe(3);
    same.release();

    transport.sockets[0]!.handlers.closed("gone");
    clock.fire();
    await tick();
    const reopened = hub.openTerminal("agent");
    frame(1);
    expect(reopened.feed.historyOff).toBe(0);
  });
});

describe("Hub liveness", () => {
  const heartbeat = () => toBinary(EventSchema, create(EventSchema, { payload: { case: "heartbeat", value: {} } }));
  const connected = async () => {
    const transport = new FakeTransport();
    const liveness = new ManualLiveness();
    const hub = new Hub(transport, new FakeClock(), new ManualVisibility(), liveness);
    hub.start();
    await tick();
    return { transport, liveness, hub };
  };

  it("replaces a socket that receives nothing, after two looks at its silence", async () => {
    const { transport, liveness, hub } = await connected();
    liveness.advance(46_000);
    expect(hub.status.get().kind).toBe("connected");
    liveness.advance(5_000);
    expect(transport.sockets[0]!.closed).toBe(true);
    expect(hub.status.get()).toMatchObject({ kind: "offline", retryInMs: 0 });
    expect(liveness.watching).toBe(0);
  });

  it("keeps a socket that the daemon's heartbeats keep alive", async () => {
    const { transport, liveness, hub } = await connected();
    for (let round = 0; round < 6; round++) {
      liveness.advance(20_000);
      transport.sockets[0]!.handlers.message(heartbeat());
    }
    liveness.advance(5_000);
    liveness.advance(5_000);
    expect(transport.sockets[0]!.closed).toBe(false);
    expect(hub.status.get().kind).toBe("connected");
  });

  it("counts a message that a waking page delivers late", async () => {
    const { transport, liveness, hub } = await connected();
    // Asleep for a minute: the first look after waking only marks the silence.
    liveness.advance(60_000);
    transport.sockets[0]!.handlers.message(heartbeat());
    liveness.advance(5_000);
    expect(hub.status.get().kind).toBe("connected");
  });

  it("replaces a socket that stays silent after the network comes back", async () => {
    const { transport, liveness, hub } = await connected();
    liveness.online();
    liveness.advance(5_000);
    // A surviving idle socket gets a heartbeat within this grace; only then is silence proof.
    expect(hub.status.get().kind).toBe("connected");
    liveness.advance(20_000);
    expect(transport.sockets[0]!.closed).toBe(true);
    expect(hub.status.get()).toMatchObject({ kind: "offline", reason: "the network changed" });
  });

  it("keeps a socket that receives soon after the network comes back", async () => {
    const { transport, liveness, hub } = await connected();
    liveness.online();
    liveness.advance(15_000);
    transport.sockets[0]!.handlers.message(heartbeat());
    liveness.advance(15_000);
    expect(hub.status.get().kind).toBe("connected");
  });

  it("stops watching when stopped", async () => {
    const { liveness, hub } = await connected();
    expect(liveness.watching).toBe(1);
    hub.stop();
    expect(liveness.watching).toBe(0);
  });
});
