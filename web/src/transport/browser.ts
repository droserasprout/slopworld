//! Same-origin browser transport. Production uses the HttpOnly session cookie.
//! The trusted Vite preview can authenticate upstream with its daemon token.

import { DaemonHttpError, type DaemonSocket, type HttpMethod, type SocketHandlers, type Transport } from "./types";
import { SESSION_HEADER } from "../protocol/gen/routes";

const PROTOCOL = "slopworld.protobuf.v2";
const CONNECT_TIMEOUT_MS = 5000;

export class BrowserTransport implements Transport {
  readonly kind = "browser";

  async http(method: HttpMethod, path: string, body?: Uint8Array, keepalive?: boolean, caller?: string, signal?: AbortSignal): Promise<Uint8Array> {
    const headers = new Headers({ "content-type": "application/x-protobuf" });
    if (caller) headers.set(SESSION_HEADER, caller);
    const response = await fetch(path, {
      method,
      keepalive,
      headers,
      body: body && method !== "GET" ? new Uint8Array(body) : undefined,
      credentials: "same-origin",
      redirect: "error",
      signal,
    });
    const bytes = new Uint8Array(await response.arrayBuffer());
    if (!response.ok) throw new DaemonHttpError(response.status, bytes, `${method} ${path}: HTTP ${response.status}`);
    return bytes;
  }

  async connect(handlers: SocketHandlers): Promise<DaemonSocket> {
    // Browsers hide the HTTP status of a failed WebSocket upgrade.
    const health = await fetch("/api/health", {
      cache: "no-store",
      headers: { "content-type": "application/x-protobuf" },
      credentials: "same-origin",
      redirect: "error",
      signal: AbortSignal.timeout(CONNECT_TIMEOUT_MS),
    });
    if (health.status === 401 && !import.meta.env.DEV) {
      location.replace("/pair");
    }
    if (!health.ok) {
      throw new Error(`Daemon authentication check failed (HTTP ${health.status})`);
    }
    const healthReply = new Uint8Array(await health.arrayBuffer());

    const url = new URL("/ws", location.href);
    url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
    const socket = new WebSocket(url, PROTOCOL);
    socket.binaryType = "arraybuffer";
    return new Promise((resolve, reject) => {
      let open = false;
      let done = false;
      const timer = setTimeout(() => socket.close(), CONNECT_TIMEOUT_MS);
      const finish = (reason: string) => {
        if (done) return;
        done = true;
        clearTimeout(timer);
        if (open) handlers.closed(reason);
        else reject(new Error(reason));
      };
      socket.onopen = () => {
        if (done) {
          socket.close();
          return;
        }
        clearTimeout(timer);
        open = true;
        resolve({
          health: healthReply,
          send: (bytes) => {
            if (socket.readyState === WebSocket.OPEN) socket.send(bytes as Uint8Array<ArrayBuffer>);
          },
          close: () => socket.close(),
        });
      };
      socket.onmessage = (event) => {
        if (!done && event.data instanceof ArrayBuffer) handlers.message(new Uint8Array(event.data));
      };
      socket.onerror = () => finish("socket error");
      socket.onclose = (event) => finish(event.reason || `socket closed (${event.code})`);
    });
  }
}
