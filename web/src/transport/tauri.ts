//! Tauri transport. The Rust side reads the endpoint descriptor, holds the token,
//! speaks the deflate subprotocol and hands the webview complete Event payloads.

import { Channel, invoke } from "@tauri-apps/api/core";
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

  async http(method: HttpMethod, path: string, body?: Uint8Array): Promise<Uint8Array> {
    try {
      const reply = await invoke("daemon_http", body ?? new Uint8Array(), {
        headers: { "x-method": method, "x-path": path },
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
    let closed = false;
    const messages = new Channel<ArrayBuffer>();
    messages.onmessage = (payload) => {
      if (!closed) handlers.message(bytesOf(payload));
    };
    const status = new Channel<SocketStatus>();
    status.onmessage = (event) => {
      if (closed) return;
      closed = true;
      handlers.closed(event.reason);
    };
    const id = await invoke<number>("daemon_connect", { messages, status });
    return {
      send: (bytes) => {
        if (closed) return;
        invoke("daemon_send", bytes, { headers: { "x-socket": String(id) } }).catch(() => undefined);
      },
      close: () => {
        invoke("daemon_close", { id }).catch(() => undefined);
      },
    };
  }
}
