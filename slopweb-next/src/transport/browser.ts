//! Same-origin browser transport. A host proxy (the Vite dev server, later the
//! slopweb host) adds the daemon credential, so page code never sees it.

import { DaemonHttpError, type DaemonSocket, type HttpMethod, type SocketHandlers, type Transport } from "./types";

const PROTOCOL = "slopworld.protobuf.v2";
const CONNECT_TIMEOUT_MS = 5000;

export class BrowserTransport implements Transport {
  readonly kind = "browser";

  async http(method: HttpMethod, path: string, body?: Uint8Array): Promise<Uint8Array> {
    const response = await fetch(path, {
      method,
      headers: { "content-type": "application/x-protobuf" },
      body: body && method !== "GET" ? new Uint8Array(body) : undefined,
      redirect: "error",
    });
    const bytes = new Uint8Array(await response.arrayBuffer());
    if (!response.ok) throw new DaemonHttpError(response.status, bytes, `${method} ${path}: HTTP ${response.status}`);
    return bytes;
  }

  connect(handlers: SocketHandlers): Promise<DaemonSocket> {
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
        clearTimeout(timer);
        open = true;
        resolve({
          send: (bytes) => {
            if (socket.readyState === WebSocket.OPEN) socket.send(bytes as Uint8Array<ArrayBuffer>);
          },
          close: () => socket.close(),
        });
      };
      socket.onmessage = (event) => {
        if (event.data instanceof ArrayBuffer) handlers.message(new Uint8Array(event.data));
      };
      socket.onerror = () => finish("socket error");
      socket.onclose = (event) => finish(event.reason || `socket closed (${event.code})`);
    });
  }
}
