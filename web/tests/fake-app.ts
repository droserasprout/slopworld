//! A small `AppContext` for watcher tests: a real `Hub` on a hand-driven transport and
//! clock, a real `Workspace`, and only the services the watchers under test touch.

import { create, type MessageInitShape, toBinary } from "@bufbuild/protobuf";
import { vi } from "vitest";
import type { AppContext } from "../src/app/context";
import type { BrowseScope } from "../src/app/services/projects";
import { Hub, type HubClock } from "../src/hub/hub";
import { Value } from "../src/hub/value";
import { EventSchema, type SessionViewSchema } from "../src/protocol/gen/slopworld_pb";
import type { DaemonSocket, HttpMethod, SocketHandlers, Transport } from "../src/transport/types";
import { Workspace } from "../src/workspace/workspace";

/** Timers by handle: a cancelled timer never fires. */
class ManualClock implements HubClock {
  #id = 0;
  readonly timers = new Map<number, () => void>();
  setTimeout(callback: () => void): unknown {
    this.timers.set(++this.#id, callback);
    return this.#id;
  }
  clearTimeout(handle: unknown): void {
    this.timers.delete(handle as number);
  }
  fire(): void {
    const timers = [...this.timers.values()];
    this.timers.clear();
    for (const timer of timers) timer();
  }
}

class FakeDaemon implements Transport {
  readonly kind = "browser";
  handlers: SocketHandlers | null = null;
  readonly calls: string[] = [];
  async http(method: HttpMethod, path: string): Promise<Uint8Array> {
    this.calls.push(`${method} ${path}`);
    return new Uint8Array();
  }
  async connect(handlers: SocketHandlers): Promise<DaemonSocket> {
    this.handlers = handlers;
    return { send() {}, close() {} };
  }
}

export type SessionInit = MessageInitShape<typeof SessionViewSchema>;

const scope = { key: "k", root: "/repo", project: "p", projectId: "p" } as BrowseScope;

export function fakeApp() {
  const transport = new FakeDaemon();
  const clock = new ManualClock();
  const hub = new Hub(transport, clock);
  const workspace = new Workspace(() => true);
  const stat = vi.fn(async (_target: { path: string }) => ({ isFile: true, stamp: "1" }));
  const tools = vi.fn(async () => ({}));
  const deviceLayer = new Value<{ shared: Record<string, unknown>; device: Record<string, unknown> }>({
    shared: {},
    device: {},
  });
  const app = {
    hub,
    workspace,
    services: {
      projects: { knownScopes: new Value([scope]) },
      files: { stat },
      readers: { tools },
      preferences: { layers: deviceLayer },
    },
  } as unknown as AppContext;

  const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
  return {
    app,
    hub,
    workspace,
    clock,
    transport,
    stat,
    tools,
    preferences: deviceLayer,
    async connect() {
      hub.start();
      await vi.waitFor(() => {
        if (!hub.connected) throw new Error("not connected");
      });
    },
    /** Lose the socket and reconnect on the clock's retry. */
    async reconnect() {
      transport.handlers!.closed("gone");
      clock.fire();
      await vi.waitFor(() => {
        if (!hub.connected) throw new Error("not connected");
      });
    },
    sessions(...sessions: SessionInit[]) {
      transport.handlers!.message(
        toBinary(EventSchema, create(EventSchema, { payload: { case: "sessions", value: { sessions } } })),
      );
    },
    stops: () => transport.calls.filter((call) => call.endsWith("/stop")),
    settle,
  };
}

/** A pager or diff session the daemon lists as a host reader. */
export const readerSession = (name: string, intent = "view"): SessionInit => ({
  name,
  host: true,
  intent,
  runtime: { alive: true, runId: 1n },
});

/** Props of a terminal pane showing a pager on `path`. */
export const pagerProps = (session: string, path = "a.ts") => ({
  session,
  reader: "files",
  intent: "view",
  scope: "k",
  path,
});
