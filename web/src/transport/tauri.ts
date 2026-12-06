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

function randomRequestBase(): number {
  const [high, low] = crypto.getRandomValues(new Uint32Array(2));
  return (high! & 0xfffff) * 2 ** 32 + low!;
}

export class TauriTransport implements Transport {
  readonly kind = "tauri";
  #active: number | undefined;
  #attempt = 0;
  /**
   * Cancellable request IDs. The bridge outlives a page load and may still hold a
   * cancel mark for an ID this page's predecessor used, so each page starts counting
   * at a random point (52 bits; the count stays a safe integer).
   */
  #nextRequest = randomRequestBase();

  async http(
    method: HttpMethod,
    path: string,
    body?: Uint8Array,
    _keepalive?: boolean,
    caller?: string,
    signal?: AbortSignal,
  ): Promise<Uint8Array> {
    const id = this.#active;
    if (id === undefined) throw new Error("Waiting for the daemon connection.");
    signal?.throwIfAborted();
    // An abort cancels the bridge's request, which drops the daemon's, as `fetch` does.
    const request = signal ? ++this.#nextRequest : undefined;
    let settled = false;
    const cancel = () => {
      if (!settled) invoke("daemon_http_cancel", { id: request }).catch(() => undefined);
    };
    signal?.addEventListener("abort", cancel, { once: true });
    try {
      const headers: Record<string, string> = { "x-method": method, "x-path": path, "x-socket": String(id) };
      if (caller) headers[SESSION_HEADER] = caller;
      if (request !== undefined) headers["x-request"] = String(request);
      const reply = await invoke("daemon_http", body ?? new Uint8Array(), {
        headers,
      });
      signal?.throwIfAborted();
      return bytesOf(reply);
    } catch (error) {
      signal?.throwIfAborted();
      const failure = error as Partial<HttpFailure>;
      if (typeof failure?.status === "number")
        throw new DaemonHttpError(failure.status, Uint8Array.from(failure.body ?? []), failure.message ?? "HTTP error");
      throw error instanceof Error ? error : new Error(String(error));
    } finally {
      settled = true;
      signal?.removeEventListener("abort", cancel);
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
