//! Tauri transport. The Rust side reads the endpoint descriptor, holds the token,
//! speaks the deflate subprotocol and hands the webview complete Event payloads.

import { Channel, invoke } from "@tauri-apps/api/core";
import { SESSION_HEADER } from "../protocol/gen/routes";
import { DaemonHttpError, type DaemonSocket, type HttpMethod, type SocketHandlers, type Transport } from "./types";

interface HttpFailure {
  status: number;
  message: string;
  body: number[];
}

type SocketStatus = { kind: "closed"; reason: string };

function bytesOf(value: unknown): Uint8Array {
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  if (value instanceof Uint8Array) return value;
  if (Array.isArray(value)) return Uint8Array.from(value as number[]);
  throw new Error("unexpected IPC payload");
}

export class TauriTransport implements Transport {
  readonly kind = "tauri";
  #active: number | undefined;
  #attempt = 0;

  async http(
    method: HttpMethod,
    path: string,
    body?: Uint8Array,
    _keepalive?: boolean,
    caller?: string,
  ): Promise<Uint8Array> {
    const id = this.#active;
    if (id === undefined) throw new Error("Waiting for the daemon connection.");
    try {
      const headers: Record<string, string> = { "x-method": method, "x-path": path, "x-socket": String(id) };
      if (caller) headers[SESSION_HEADER] = caller;
      const reply = await invoke("daemon_http", body ?? new Uint8Array(), {
        headers,
      });
      return bytesOf(reply);
    } catch (error) {
      const failure = error as Partial<HttpFailure>;
      if (typeof failure?.status === "number")
        throw new DaemonHttpError(failure.status, Uint8Array.from(failure.body ?? []), failure.message ?? "HTTP error");
      throw error instanceof Error ? error : new Error(String(error));
    }
  }

  async connect(handlers: SocketHandlers): Promise<DaemonSocket> {
    const attempt = ++this.#attempt;
    let id: number | undefined;
    let closed = false;
    const messages = new Channel<ArrayBuffer>();
    messages.onmessage = (payload) => {
      if (!closed) handlers.message(bytesOf(payload));
    };
    const status = new Channel<SocketStatus>();
    status.onmessage = (event) => {
      if (closed) return;
      closed = true;
      if (id !== undefined && this.#active === id) this.#active = undefined;
      handlers.closed(event.reason);
    };
    const connection = await invoke<{ id: number; endpointIdentity: number }>("daemon_connect", { messages, status });
    id = connection.id;
    if (closed || attempt !== this.#attempt) {
      void invoke("daemon_close", { id }).catch(() => undefined);
      throw new Error("Daemon socket was replaced while connecting.");
    }
    this.#active = id;
    return {
      endpointIdentity: connection.endpointIdentity,
      send: (bytes) => {
        if (closed) return;
        invoke("daemon_send", bytes, { headers: { "x-socket": String(id) } }).catch(() => undefined);
      },
      close: () => {
        if (this.#active === id) this.#active = undefined;
        invoke("daemon_close", { id }).catch(() => undefined);
      },
    };
  }
}
