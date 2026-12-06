//! Daemon transport contract shared by the browser and Tauri shells.
//!
//! A transport moves opaque Protobuf bytes. It owns credentials and the socket
//! subprotocol; the hub owns connection generations, decoding, and retry policy.

export type HttpMethod = "GET" | "POST" | "PUT" | "DELETE" | "PATCH";

/** A daemon HTTP failure. `body` holds the daemon's bounded Protobuf `Error`, if any. */
export class DaemonHttpError extends Error {
  constructor(
    readonly status: number,
    readonly body: Uint8Array,
    message: string,
  ) {
    super(message);
  }
}

export interface SocketHandlers {
  /** One complete daemon `Event`, already inflated. */
  message(bytes: Uint8Array): void;
  /** Called once, after which the socket delivers nothing further. */
  closed(reason: string): void;
}

export interface DaemonSocket {
  readonly endpointIdentity?: number;
  /** The `/api/health` reply read while connecting, so the hub need not read it again. */
  readonly health?: Uint8Array;
  send(bytes: Uint8Array): void;
  close(): void;
}

export interface Transport {
  readonly kind: "browser" | "tauri";
  /** `path` is a daemon route such as `/api/sessions`. */
  http(
    method: HttpMethod,
    path: string,
    body?: Uint8Array,
    keepalive?: boolean,
    caller?: string,
    signal?: AbortSignal,
  ): Promise<Uint8Array>;
  /** Resolves once the socket is open; rejects if it never opens. */
  connect(handlers: SocketHandlers): Promise<DaemonSocket>;
}
