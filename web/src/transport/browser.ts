//! Same-origin browser transport. Production uses the HttpOnly session cookie.
//! The trusted Vite preview can authenticate upstream with its daemon token.

import { SESSION_HEADER } from "../protocol/gen/routes";
import { clientHeaders, proofProtocols } from "./browserProof";
import { daemonPath } from "./daemonPath";
import { PairingRequired, pairingEnd } from "./pairing";
import { recordRequest, requestTimingEnabled } from "./requestTiming";
import { DEFLATE_PROTOCOL, MessageInflater, PROTOCOL } from "./socketDeflate";
import { DaemonHttpError, type DaemonSocket, type HttpMethod, type SocketHandlers, type Transport } from "./types";

const CONNECT_TIMEOUT_MS = 5000;

export class BrowserTransport implements Transport {
  readonly kind = "browser";

  async http(
    method: HttpMethod,
    path: string,
    body?: Uint8Array,
    keepalive?: boolean,
    caller?: string,
    signal?: AbortSignal,
  ): Promise<Uint8Array> {
    const headers = new Headers(clientHeaders());
    if (caller) headers.set(SESSION_HEADER, caller);
    const startedAt = requestTimingEnabled() ? performance.now() : undefined;
    let response: Response;
    let bytes: Uint8Array;
    try {
      response = await fetch(daemonPath(path), {
        method,
        keepalive,
        headers,
        body: body && method !== "GET" ? new Uint8Array(body) : undefined,
        credentials: "same-origin",
        redirect: "error",
        signal,
      });
      bytes = new Uint8Array(await response.arrayBuffer());
    } catch (error) {
      // An aborted or failed fetch is often the slowest one; keep it in the timing log.
      if (startedAt !== undefined) recordRequest(method, path, startedAt, signal?.aborted ? "aborted" : "failed");
      throw error;
    }
    if (startedAt !== undefined) recordRequest(method, path, startedAt, response);
    if (!response.ok) throw new DaemonHttpError(response.status, bytes, `${method} ${path}: HTTP ${response.status}`);
    return bytes;
  }

  async connect(handlers: SocketHandlers): Promise<DaemonSocket> {
    // The health check and the socket start together: the check is only there to name
    // a refusal, since browsers hide the HTTP status of a failed WebSocket upgrade.
    const health = checkHealth();
    health.catch(() => undefined);
    let opening: Opening;
    try {
      opening = openSocket(handlers);
    } catch (error) {
      // A socket the browser refuses to create (a malformed proof protocol, say) still
      // lets health name a refusal first: a revoked pairing asks to pair again.
      await health;
      throw error;
    }
    // Health decides the error: a refused socket says nothing about why.
    let healthReply: Uint8Array;
    try {
      healthReply = await health;
    } catch (error) {
      opening.abandon();
      throw error;
    }
    const socket = await opening.socket;
    opening.commit();
    return { ...socket, health: healthReply };
  }
}

/** The health reply; rejects with the reason a connect cannot go on. */
async function checkHealth(): Promise<Uint8Array> {
  const health = await fetch(daemonPath("/api/health"), {
    cache: "no-store",
    headers: clientHeaders(),
    credentials: "same-origin",
    redirect: "error",
    signal: AbortSignal.timeout(CONNECT_TIMEOUT_MS),
  });
  // The page stays, drafts and all: the hub asks to pair again in place.
  if (health.status === 401 && !import.meta.env.DEV) {
    throw new PairingRequired(pairingEnd(new Uint8Array(await health.arrayBuffer())));
  }
  // A proxy in front of a stopped daemon answers 502-504: not an authentication problem.
  if (health.status >= 502 && health.status <= 504) {
    throw new Error(`Daemon unreachable (HTTP ${health.status})`);
  }
  if (!health.ok) {
    throw new Error(`Daemon authentication check failed (HTTP ${health.status})`);
  }
  return new Uint8Array(await health.arrayBuffer());
}

interface Opening {
  /** The open socket, before the health reply joins it. */
  readonly socket: Promise<Omit<DaemonSocket, "health">>;
  /**
   * Hand the open socket to the connect: from here a failure reports `closed`.
   * Throws when it already failed while the health check was outstanding.
   */
  commit(): void;
  /** Close the socket without reporting it, open or not: the connect failed elsewhere. */
  abandon(): void;
}

/**
 * Open the daemon socket. Messages that arrive before the connect resolves go to the
 * handlers at once; the hub holds a generation's early messages until it commits.
 */
function openSocket(handlers: SocketHandlers): Opening {
  const url = new URL(daemonPath("/ws"), location.href);
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  // The daemon compresses its messages when offered the deflate protocol.
  const socket = new WebSocket(url, [DEFLATE_PROTOCOL, PROTOCOL, ...proofProtocols()]);
  socket.binaryType = "arraybuffer";
  let inflater: MessageInflater | undefined;
  let committed = false;
  let failure: string | undefined;
  let done = false;
  const timer = setTimeout(() => socket.close(), CONNECT_TIMEOUT_MS);
  const opened = new Promise<Omit<DaemonSocket, "health">>((resolve, reject) => {
    const finish = (reason: string) => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      if (committed) handlers.closed(reason);
      else {
        failure = reason;
        reject(new Error(reason));
      }
    };
    socket.onopen = () => {
      if (done) {
        socket.close();
        return;
      }
      clearTimeout(timer);
      if (socket.protocol === DEFLATE_PROTOCOL) inflater = new MessageInflater();
      resolve({
        send: (bytes) => {
          if (socket.readyState === WebSocket.OPEN) socket.send(bytes as Uint8Array<ArrayBuffer>);
        },
        close: () => socket.close(),
      });
    };
    socket.onmessage = (event) => {
      if (done || !(event.data instanceof ArrayBuffer)) return;
      let message: Uint8Array = new Uint8Array(event.data);
      if (inflater) {
        try {
          message = inflater.inflate(message);
        } catch (error) {
          // A lost or corrupt segment desynchronizes the stream: start a new socket.
          finish(`compressed stream failed: ${error instanceof Error ? error.message : String(error)}`);
          socket.close();
          return;
        }
      }
      handlers.message(message);
    };
    socket.onerror = () => finish("socket error");
    socket.onclose = (event) => finish(event.reason || `socket closed (${event.code})`);
  });
  // A socket that fails while the health check decides the error is not awaited.
  opened.catch(() => undefined);
  return {
    socket: opened,
    commit: () => {
      if (failure !== undefined) throw new Error(failure);
      committed = true;
    },
    abandon: () => {
      done = true;
      clearTimeout(timer);
      socket.close();
    },
  };
}
