//! A connected `Hub` stand-in for service tests: calls are recorded and answered by route.

import { vi } from "vitest";
import type { Hub } from "../src/hub/hub";
import { Value } from "../src/hub/value";
import { ManualVisibility } from "../src/platform/pageVisibility";

type Reply = (options: { params?: Record<string, string>; query?: object; body?: object }) => unknown;

export function fakeHub(replies: Record<string, Reply> = {}) {
  const calls: { route: string; options: object }[] = [];
  const state = {
    connected: true,
    generation: 1,
    endpointIdentity: new Value(0),
    sessions: new Value<readonly unknown[]>([]),
    status: new Value({ kind: "connected" }),
    page: new ManualVisibility(),
    transport: { kind: "browser" },
    clock: { setTimeout: () => 0, clearTimeout() {} },
    on: () => () => {},
    onConnected: () => () => {},
    send: vi.fn(() => true),
    refreshSessions: vi.fn(async () => {}),
    async call(name: string, method: string, options: object = {}) {
      const route = `${method} ${name}`;
      calls.push({ route, options });
      return (await replies[route]?.(options)) ?? {};
    },
  };
  return {
    hub: state as unknown as Hub,
    calls,
    routes: () => calls.map(({ route }) => route),
    /** The options of the last call to a route. */
    last: (route: string) => calls.filter((call) => call.route === route).at(-1)?.options,
    /** Drop the connection and come back as the next one. */
    reconnect: () => void state.generation++,
    disconnect: () => {
      state.connected = false;
    },
    state,
  };
}
