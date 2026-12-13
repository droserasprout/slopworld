import { describe, expect, it } from "vitest";
import type { Hub } from "../src/hub/hub";
import { LatestRequest } from "../src/hub/latestRequest";

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((done, fail) => {
    resolve = done;
    reject = fail;
  });
  return { promise, resolve, reject };
}

const settle = () => new Promise<void>((done) => setTimeout(done, 0));

/** Timers run only when the test says so. */
function manualTimers() {
  const pending = new Map<number, { run: () => void; ms: number }>();
  let next = 0;
  return {
    pending,
    setTimeout: (run: () => void, ms: number) => {
      pending.set(++next, { run, ms });
      return next;
    },
    clearTimeout: (timer: unknown) => void pending.delete(timer as number),
    fire() {
      const due = [...pending.entries()];
      pending.clear();
      for (const [, { run }] of due) run();
    },
  };
}

function setup(options: { delay?: number; retries?: number } = {}) {
  const listeners = new Set<(generation: number) => void>();
  const hub = {
    connected: true,
    generation: 1,
    listeners,
    onConnected(listener: (generation: number) => void) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    /** A new socket, as `Hub.#connect` commits it. */
    reconnect() {
      hub.generation++;
      hub.connected = true;
      for (const listener of [...listeners]) listener(hub.generation);
    },
  };
  const replies: ReturnType<typeof deferred<string>>[] = [];
  const asked: string[] = [];
  const timers = manualTimers();
  const request = new LatestRequest<string, string>(
    hub as unknown as Hub,
    (input) => {
      asked.push(input);
      const reply = deferred<string>();
      replies.push(reply);
      return reply.promise;
    },
    { ...options, timers },
  );
  const state = () => [request.value.get(), request.busy.get(), request.error.get()];
  return { hub, request, replies, asked, timers, state };
}

describe("latest request", () => {
  it("publishes only the newest input's reply", async () => {
    const { request, replies, state } = setup();
    request.ask("a");
    request.ask("b");
    expect(state()).toEqual([undefined, true, null]);
    replies[1]!.resolve("B");
    await settle();
    expect(state()).toEqual(["B", false, null]);
    replies[0]!.resolve("A");
    await settle();
    expect(state()).toEqual(["B", false, null]);
  });

  it("is busy through the delay and asks once for the last input", async () => {
    const { request, asked, replies, timers, state } = setup({ delay: 200 });
    request.ask("a");
    request.ask("ab");
    expect(state()).toEqual([undefined, true, null]);
    expect(asked).toEqual([]);
    timers.fire();
    expect(asked).toEqual(["ab"]);
    replies[0]!.resolve("done");
    await settle();
    expect(state()).toEqual(["done", false, null]);
  });

  it("clears for an undefined input and shows a failed input's error without asking", () => {
    const { request, asked, state } = setup();
    request.ask("a");
    request.ask(undefined);
    expect(state()).toEqual([undefined, false, null]);
    request.ask(undefined, "Enter a name.");
    expect(state()).toEqual([undefined, false, "Enter a name."]);
    expect(asked).toEqual(["a"]);
  });

  it("retries a failure with a growing wait, then keeps the last error", async () => {
    const { request, asked, replies, timers, state } = setup({ retries: 1 });
    request.ask("a");
    replies[0]!.reject(new Error("busy"));
    await settle();
    expect(state()).toEqual([undefined, false, "busy"]);
    expect([...timers.pending.values()].map(({ ms }) => ms)).toEqual([1000]);
    timers.fire();
    expect(state()).toEqual([undefined, true, null]);
    replies[1]!.reject(new Error("still busy"));
    await settle();
    expect(state()).toEqual([undefined, false, "still busy"]);
    expect(timers.pending.size).toBe(0);
    expect(asked).toEqual(["a", "a"]);
  });

  it("fails a reply that arrives on a later connection and does not retry it", async () => {
    const { hub, request, replies, timers, state } = setup({ retries: 2 });
    request.ask("a");
    hub.generation = 2;
    replies[0]!.resolve("A");
    await settle();
    expect(state()[0]).toBeUndefined();
    expect(state()[2]).toMatch(/Connection changed/);
    expect(timers.pending.size).toBe(0);
  });

  it("drops the request in flight and its pending retry on stop", async () => {
    const { request, replies, timers, state } = setup({ delay: 200, retries: 1 });
    request.ask("a");
    request.stop();
    expect(timers.pending.size).toBe(0);
    request.ask("b");
    timers.fire();
    replies[0]!.reject(new Error("busy"));
    await settle();
    expect(timers.pending.size).toBe(1);
    request.stop();
    expect(timers.pending.size).toBe(0);
    expect(state()).toEqual([undefined, false, "busy"]);
  });

  it("asks the new connection again for an input whose reply a reconnect lost", async () => {
    const { hub, request, replies, asked, state } = setup();
    request.ask("a");
    hub.reconnect();
    replies[0]!.resolve("stale");
    replies[1]!.resolve("A");
    await settle();
    expect(asked).toEqual(["a", "a"]);
    expect(state()).toEqual(["A", false, null]);
  });

  it("recovers a failed input on reconnect, as a form's preview must", async () => {
    const { hub, request, replies, asked, state } = setup();
    hub.connected = false;
    request.ask("a");
    await settle();
    expect(state()).toEqual([undefined, false, "Not connected to the daemon."]);
    expect(asked).toEqual([]);
    hub.reconnect();
    replies[0]!.resolve("A");
    await settle();
    expect(state()).toEqual(["A", false, null]);
  });

  it("keeps a reply already shown across a reconnect", async () => {
    const { hub, request, replies, asked, state } = setup();
    request.ask("a");
    replies[0]!.resolve("A");
    await settle();
    hub.reconnect();
    expect(asked).toEqual(["a"]);
    expect(state()).toEqual(["A", false, null]);
  });

  it("follows reconnects only while it has an input", () => {
    const { hub, request } = setup();
    request.ask("a");
    expect(hub.listeners.size).toBe(1);
    request.ask(undefined);
    expect(hub.listeners.size).toBe(0);
    request.ask("b");
    request.stop();
    expect(hub.listeners.size).toBe(0);
  });

  it("keeps an answered input whose reply is undefined across a reconnect", async () => {
    const { hub, request, replies, asked } = setup();
    request.ask("a");
    replies[0]!.resolve(undefined as unknown as string);
    await settle();
    hub.reconnect();
    expect(asked).toEqual(["a"]);
  });
});
