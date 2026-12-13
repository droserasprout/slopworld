//! A small `AppContext` for watcher tests: a real `Hub` and `Workspace` on a hand-driven transport.

import { create, type MessageInitShape, toBinary } from "@bufbuild/protobuf";
import { vi } from "vitest";
import type { AppContext } from "../src/app/context";
import type { BrowseScope } from "../src/app/services/projects";
import { FileWatches } from "../src/hub/fileWatches";
import { Hub, type HubClock } from "../src/hub/hub";
import { ManualLiveness } from "../src/hub/liveness";
import { Value } from "../src/hub/value";
import type { PageVisibility } from "../src/platform/pageVisibility";
import {
  type ClientMessage,
  EventSchema,
  type FilesChangedSchema,
  type SessionViewSchema,
} from "../src/protocol/gen/slopworld_pb";
import type { DaemonSocket, HttpMethod, SocketHandlers, Transport } from "../src/transport/types";
import { Workspace } from "../src/workspace/workspace";
import { fromBinaryClient } from "./support";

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
  readonly sent: ClientMessage["payload"][] = [];
  async http(method: HttpMethod, path: string): Promise<Uint8Array> {
    this.calls.push(`${method} ${path}`);
    return new Uint8Array();
  }
  async connect(handlers: SocketHandlers): Promise<DaemonSocket> {
    this.handlers = handlers;
    return { send: (bytes) => void this.sent.push(fromBinaryClient(bytes).payload), close() {} };
  }
}

export type SessionInit = MessageInitShape<typeof SessionViewSchema>;

const scope = { key: "k", root: "/repo", project: "p", projectId: "p" } as BrowseScope;

export function fakeApp(page?: PageVisibility) {
  const transport = new FakeDaemon();
  const clock = new ManualClock();
  // Tests drive time far past the watchdog; liveness has its own tests (`hub.test.ts`).
  const hub = new Hub(transport, clock, page, new ManualLiveness());
  const workspace = new Workspace(() => true);
  const stat = vi.fn(async (_target: { path: string }) => ({ isFile: true, stamp: "1" }));
  const deviceLayer = new Value<{ shared: Record<string, unknown>; device: Record<string, unknown> }>({
    shared: {},
    device: {},
  });
  const app = {
    hub,
    workspace,
    services: {
      projects: { knownScopes: new Value([scope]) },
      files: {
        stat,
        hostPath: ({ path }: { path: string }) => `${scope.root}/${path}`,
        watches: new FileWatches(hub),
      },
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
    preferences: deviceLayer,
    async connect() {
      hub.start();
      await vi.waitFor(() => {
        if (!hub.connected) throw new Error("not connected");
      });
    },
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
    filesChanged(value: MessageInitShape<typeof FilesChangedSchema>) {
      transport.handlers!.message(
        toBinary(EventSchema, create(EventSchema, { payload: { case: "filesChanged", value } })),
      );
    },
    /** The last paths this client asked the daemon to watch. */
    watchRequest() {
      const last = transport.sent.filter((payload) => payload.case === "watch").at(-1);
      return last?.case === "watch"
        ? { directories: last.value.directories, files: last.value.files, checkouts: last.value.checkouts }
        : undefined;
    },
    stops: () => transport.calls.filter((call) => call.endsWith("/stop")),
    settle,
  };
}
