//! A real `Hub` over a fake daemon for service tests: HTTP answered per `METHOD /path`, pushes
//! sent through the socket, and a reconnect driven by a manual clock.

import { create, type DescMessage, type MessageInitShape, toBinary } from "@bufbuild/protobuf";
import { Hub, type HubClock } from "../src/hub/hub";
import { EventSchema } from "../src/protocol/gen/slopworld_pb";
import { DaemonHttpError, type DaemonSocket, type SocketHandlers, type Transport } from "../src/transport/types";

export const tick = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

export function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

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

interface Request {
  readonly method: string;
  readonly path: string;
  readonly query: URLSearchParams;
  readonly body?: Uint8Array;
  readonly caller?: string;
}

type Handler = (request: Request) => Uint8Array | Promise<Uint8Array>;

/** Encode a reply message. */
export const reply = <S extends DescMessage>(schema: S, init: MessageInitShape<S> = {} as MessageInitShape<S>) =>
  toBinary(schema, create(schema, init));

/** A daemon error reply with a status line. */
export const refusal = (status: number, message: string) => new DaemonHttpError(status, new Uint8Array(), message);

export async function routedHub() {
  const clock = new ManualClock();
  const handlers = new Map<string, Handler>();
  const requests: Request[] = [];
  let socket: SocketHandlers | null = null;
  /** The daemon the next socket reaches. */
  let identity: number | undefined;
  const transport: Transport = {
    kind: "browser",
    async http(method, url, body, _keepalive, caller) {
      const [path = "", search = ""] = url.split("?");
      const request = { method, path, query: new URLSearchParams(search), body, caller };
      const handler = handlers.get(`${method} ${path}`);
      if (!handler) return new Uint8Array();
      requests.push(request);
      return handler(request);
    },
    async connect(next: SocketHandlers): Promise<DaemonSocket> {
      socket = next;
      return { send() {}, close() {}, endpointIdentity: identity };
    },
  };
  const hub = new Hub(transport, clock);
  hub.start();
  await tick();
  return {
    hub,
    requests,
    /** Requests to one route, oldest first. */
    to: (route: string) => requests.filter(({ method, path }) => `${method} ${path}` === route),
    route(route: string, handler: Handler) {
      handlers.set(route, handler);
    },
    push(payload: MessageInitShape<typeof EventSchema>["payload"]) {
      socket?.message(toBinary(EventSchema, create(EventSchema, { payload })));
    },
    /** Drop the socket and connect again as the next generation. */
    async reconnect() {
      socket?.closed("gone");
      clock.fire();
      await tick();
    },
    /** Connect to another daemon: a reconnect with a new endpoint identity. */
    async switchDaemon(next: number) {
      identity = next;
      await this.reconnect();
    },
  };
}
