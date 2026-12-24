import { describe, expect, it } from "vitest";
import type { Hub } from "../src/hub/hub";
import { LatestRequest } from "../src/hub/latestRequest";
import { deferred, ManualClock, tick } from "./support";

function setup(options: { delay?: number; retries?: number } = {}) {
  const listeners = new Set<(generation: number) => void>();
  const clock = new ManualClock();
  const hub = {
    clock,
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
  const request = new LatestRequest<string, string>(
    hub as unknown as Hub,
    (input) => {
      asked.push(input);
      const reply = deferred<string>();
      replies.push(reply);
      return reply.promise;
    },
    options,
  );
  const state = () => [request.value.get(), request.busy.get(), request.error.get()];
  return { hub, request, replies, asked, clock, state };
}

describe("latest request", () => {
  it("publishes only the newest input's reply", async () => {
    const { request, replies, state } = setup();
    request.ask("a");
    request.ask("b");
    expect(state()).toEqual([undefined, true, null]);
    replies[1]!.resolve("B");
    await tick();
    expect(state()).toEqual(["B", false, null]);
    replies[0]!.resolve("A");
    await tick();
    expect(state()).toEqual(["B", false, null]);
  });

  it("is busy through the delay and asks once for the last input", async () => {
    const { request, asked, replies, clock, state } = setup({ delay: 200 });
    request.ask("a");
    request.ask("ab");
    expect(state()).toEqual([undefined, true, null]);
    expect(asked).toEqual([]);
    clock.fire();
    expect(asked).toEqual(["ab"]);
    replies[0]!.resolve("done");
    await tick();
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
    const { request, asked, replies, clock, state } = setup({ retries: 1 });
    request.ask("a");
    replies[0]!.reject(new Error("busy"));
    await tick();
    expect(state()).toEqual([undefined, false, "busy"]);
    expect(clock.delays).toEqual([1000]);
    clock.fire();
    expect(state()).toEqual([undefined, true, null]);
    replies[1]!.reject(new Error("still busy"));
    await tick();
    expect(state()).toEqual([undefined, false, "still busy"]);
    expect(clock.timers.size).toBe(0);
    expect(asked).toEqual(["a", "a"]);
  });

  it("fails a reply that arrives on a later connection and does not retry it", async () => {
    const { hub, request, replies, clock, state } = setup({ retries: 2 });
    request.ask("a");
    hub.generation = 2;
    replies[0]!.resolve("A");
    await tick();
    expect(state()[0]).toBeUndefined();
    expect(state()[2]).toMatch(/Connection changed/);
    expect(clock.timers.size).toBe(0);
  });

  it("drops the request in flight and its pending retry on stop", async () => {
    const { request, replies, clock, state } = setup({ delay: 200, retries: 1 });
    request.ask("a");
    request.stop();
    expect(clock.timers.size).toBe(0);
    request.ask("b");
    clock.fire();
    replies[0]!.reject(new Error("busy"));
    await tick();
    expect(clock.timers.size).toBe(1);
    request.stop();
    expect(clock.timers.size).toBe(0);
    expect(state()).toEqual([undefined, false, "busy"]);
  });

  it("asks the new connection again for an input whose reply a reconnect lost", async () => {
    const { hub, request, replies, asked, state } = setup();
    request.ask("a");
    hub.reconnect();
    replies[0]!.resolve("stale");
    replies[1]!.resolve("A");
    await tick();
    expect(asked).toEqual(["a", "a"]);
    expect(state()).toEqual(["A", false, null]);
  });

  it("recovers a failed input on reconnect, as a form's preview must", async () => {
    const { hub, request, replies, asked, state } = setup();
    hub.connected = false;
    request.ask("a");
    await tick();
    expect(state()).toEqual([undefined, false, "Not connected to the daemon."]);
    expect(asked).toEqual([]);
    hub.reconnect();
    replies[0]!.resolve("A");
    await tick();
    expect(state()).toEqual(["A", false, null]);
  });

  it("keeps a reply already shown across a reconnect", async () => {
    const { hub, request, replies, asked, state } = setup();
    request.ask("a");
    replies[0]!.resolve("A");
    await tick();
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
    await tick();
    hub.reconnect();
    expect(asked).toEqual(["a"]);
  });
});
