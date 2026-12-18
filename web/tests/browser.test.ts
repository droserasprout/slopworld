import { constants, createDeflateRaw } from "node:zlib";
import { create, toBinary } from "@bufbuild/protobuf";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ErrorSchema } from "../src/protocol/gen/slopworld_pb";
import { BrowserTransport } from "../src/transport/browser";
import { PairingRequired } from "../src/transport/pairing";
import { DEFLATE_PROTOCOL, PROTOCOL } from "../src/transport/socketDeflate";

class FakeSocket {
  static readonly OPEN = 1;
  static sockets: FakeSocket[] = [];
  readonly url: string;
  readonly protocols: string[];
  binaryType = "blob";
  protocol = "";
  readyState = 0;
  sent: Uint8Array[] = [];
  closes = 0;
  onopen: (() => void) | null = null;
  onmessage: ((event: { data: unknown }) => void) | null = null;
  onerror: (() => void) | null = null;
  onclose: ((event: { code: number; reason: string }) => void) | null = null;

  constructor(url: URL | string, protocols: string[]) {
    this.url = String(url);
    this.protocols = protocols;
    FakeSocket.sockets.push(this);
  }
  send(bytes: Uint8Array): void {
    this.sent.push(bytes);
  }
  close(): void {
    this.closes++;
    this.readyState = 3;
  }
  open(protocol: string): void {
    this.protocol = protocol;
    this.readyState = 1;
    this.onopen?.();
  }
  deliver(bytes: Uint8Array): void {
    this.onmessage?.({ data: bytes.slice().buffer });
  }
  closedByServer(code = 1006, reason = ""): void {
    this.readyState = 3;
    this.onclose?.({ code, reason });
  }
}

/** Raw-deflate segments as the daemon writes them: one stream, a sync flush per message, tail stripped. */
async function segments(messages: Uint8Array[]): Promise<Uint8Array[]> {
  const deflate = createDeflateRaw();
  const chunks: Buffer[] = [];
  deflate.on("data", (chunk: Buffer) => chunks.push(chunk));
  const out: Uint8Array[] = [];
  for (const message of messages) {
    deflate.write(message);
    await new Promise<void>((resolve) => deflate.flush(constants.Z_SYNC_FLUSH, () => resolve()));
    out.push(new Uint8Array(Buffer.concat(chunks.splice(0)).subarray(0, -4)));
  }
  return out;
}

function stubBrowser(status = 200) {
  FakeSocket.sockets = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async () => new Response(status === 200 ? Uint8Array.of(7) : null, { status })),
  );
  vi.stubGlobal("WebSocket", FakeSocket);
  const replace = vi.fn();
  vi.stubGlobal("location", { href: "http://daemon.test/app/", replace });
  return { replace };
}

function pending<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((yes) => {
    resolve = yes;
  });
  return { promise, resolve };
}

async function connecting() {
  const handlers = { message: vi.fn(), closed: vi.fn() };
  const connected = new BrowserTransport().connect(handlers);
  await vi.waitFor(() => expect(FakeSocket.sockets.length).toBe(1));
  return { handlers, connected, socket: FakeSocket.sockets[0]! };
}

describe("browser transport", () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
    vi.unstubAllEnvs();
  });

  it("attaches same-origin credentials to Protobuf requests", async () => {
    const request = vi.fn(async () => new Response(Uint8Array.of(42)));
    vi.stubGlobal("fetch", request);

    const transport = new BrowserTransport();
    expect(await transport.http("GET", "/api/health")).toEqual(Uint8Array.of(42));
    expect(request).toHaveBeenCalledWith(
      "api/health",
      expect.objectContaining({
        credentials: "same-origin",
        redirect: "error",
      }),
    );
  });

  it("closes the socket it started alongside a failed authentication check, without reporting it", async () => {
    stubBrowser(401);
    const handlers = { message: vi.fn(), closed: vi.fn() };
    const refused = new BrowserTransport().connect(handlers);
    const [socket] = FakeSocket.sockets;
    socket!.open(PROTOCOL);
    await expect(refused).rejects.toThrow("HTTP 401");
    expect(socket!.closes).toBe(1);
    socket!.closedByServer(1000, "bye");
    expect(handlers.closed).not.toHaveBeenCalled();
  });

  it("opens the socket without waiting for the health check, which still names the outcome", async () => {
    FakeSocket.sockets = [];
    const health = pending<Response>();
    vi.stubGlobal(
      "fetch",
      vi.fn(() => health.promise),
    );
    vi.stubGlobal("WebSocket", FakeSocket);
    vi.stubGlobal("location", { href: "http://daemon.test/app/", replace: vi.fn() });
    const handlers = { message: vi.fn(), closed: vi.fn() };
    let settled = false;
    const connected = new BrowserTransport().connect(handlers).finally(() => {
      settled = true;
    });
    // The socket starts in the same turn as the health request: no round trip ahead of it.
    expect(vi.mocked(fetch)).toHaveBeenCalledTimes(1);
    expect(FakeSocket.sockets).toHaveLength(1);
    const socket = FakeSocket.sockets[0]!;
    socket.open(PROTOCOL);
    // Messages before the health reply go straight on; the hub holds them until it commits.
    socket.deliver(Uint8Array.of(5));
    await Promise.resolve();
    expect(settled).toBe(false);
    expect(handlers.message.mock.calls).toEqual([[Uint8Array.of(5)]]);
    health.resolve(new Response(Uint8Array.of(7)));
    const daemon = await connected;
    expect(daemon.health).toEqual(Uint8Array.of(7));
  });

  it("an open socket lost while the health check is outstanding rejects the connect", async () => {
    FakeSocket.sockets = [];
    const health = pending<Response>();
    vi.stubGlobal(
      "fetch",
      vi.fn(() => health.promise),
    );
    vi.stubGlobal("WebSocket", FakeSocket);
    vi.stubGlobal("location", { href: "http://daemon.test/app/", replace: vi.fn() });
    const handlers = { message: vi.fn(), closed: vi.fn() };
    const connected = new BrowserTransport().connect(handlers);
    const socket = FakeSocket.sockets[0]!;
    socket.open(PROTOCOL);
    socket.closedByServer(1001, "going away");
    health.resolve(new Response(Uint8Array.of(7)));
    await expect(connected).rejects.toThrow("going away");
    expect(handlers.closed).not.toHaveBeenCalled();
  });

  it("a refused socket waits for the health check to name the error", async () => {
    FakeSocket.sockets = [];
    const health = pending<Response>();
    vi.stubGlobal(
      "fetch",
      vi.fn(() => health.promise),
    );
    vi.stubGlobal("WebSocket", FakeSocket);
    vi.stubGlobal("location", { href: "http://daemon.test/app/", replace: vi.fn() });
    const connected = new BrowserTransport().connect({ message: vi.fn(), closed: vi.fn() });
    FakeSocket.sockets[0]!.closedByServer(1006);
    health.resolve(new Response(null, { status: 502 }));
    await expect(connected).rejects.toThrow("Daemon unreachable (HTTP 502)");
  });

  it("reports a proxy's gateway error as an unreachable daemon, not an authentication failure", async () => {
    for (const status of [502, 503, 504]) {
      stubBrowser(status);
      await expect(new BrowserTransport().connect({ message: vi.fn(), closed: vi.fn() })).rejects.toThrow(
        `Daemon unreachable (HTTP ${status})`,
      );
    }
  });

  it("asks a production client to pair again in place on 401, naming the daemon's reason", async () => {
    const { replace } = stubBrowser();
    vi.stubEnv("DEV", false);
    for (const [error, end] of [
      ["browser-session-ended", "session-ended"],
      ["browser-proof-missing", "proof-missing"],
      ["something else", "unknown"],
    ] as const) {
      vi.stubGlobal(
        "fetch",
        vi.fn(async () => new Response(toBinary(ErrorSchema, create(ErrorSchema, { error })), { status: 401 })),
      );
      const refused = new BrowserTransport().connect({ message: vi.fn(), closed: vi.fn() });
      await expect(refused).rejects.toBeInstanceOf(PairingRequired);
      await expect(refused).rejects.toMatchObject({ end });
    }
    // A proxy's own 401 has no `Error` body.
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response("denied", { status: 401 })),
    );
    await expect(new BrowserTransport().connect({ message: vi.fn(), closed: vi.fn() })).rejects.toMatchObject({
      end: "unknown",
    });
    expect(replace).not.toHaveBeenCalled();
    // Each refused connect closed the socket it started alongside the check.
    expect(FakeSocket.sockets.every((socket) => socket.closes === 1)).toBe(true);

    // The dev preview's proxy holds the token: its 401 is a plain failure.
    vi.stubEnv("DEV", true);
    await expect(new BrowserTransport().connect({ message: vi.fn(), closed: vi.fn() })).rejects.toThrow("HTTP 401");
  });

  it("lets health name the error when the browser refuses to create the socket", async () => {
    stubBrowser(401);
    vi.stubEnv("DEV", false);
    const refuse = vi.fn(() => {
      throw new SyntaxError("invalid subprotocol");
    });
    vi.stubGlobal("WebSocket", refuse);
    await expect(new BrowserTransport().connect({ message: vi.fn(), closed: vi.fn() })).rejects.toBeInstanceOf(
      PairingRequired,
    );
    // A healthy daemon leaves the browser's own error.
    stubBrowser();
    vi.stubGlobal("WebSocket", refuse);
    await expect(new BrowserTransport().connect({ message: vi.fn(), closed: vi.fn() })).rejects.toThrow(
      "invalid subprotocol",
    );
    expect(refuse).toHaveBeenCalledTimes(2);
  });

  it("sends the pairing proof stored for its path with fetches and as a socket subprotocol", async () => {
    stubBrowser();
    const stored = new Map([
      ["slopworld.browser-proof:/app/", "proof-1"],
      ["slopworld.browser-proof:/other/", "not-mine"],
    ]);
    vi.stubGlobal("localStorage", { getItem: (key: string) => stored.get(key) ?? null });

    const { socket } = await connecting();
    expect(socket.protocols).toEqual([DEFLATE_PROTOCOL, PROTOCOL, "x-slop-browser-proof.proof-1"]);
    const request = vi.mocked(fetch);
    await new BrowserTransport().http("GET", "/api/health");
    for (const [, init] of request.mock.calls) {
      expect(new Headers(init?.headers).get("x-slop-browser-proof")).toBe("proof-1");
    }
    expect(request).toHaveBeenCalledTimes(2);
  });

  it("offers deflate first on the page-relative socket URL and hands back the health reply", async () => {
    stubBrowser();
    const { connected, socket } = await connecting();
    expect(socket.url).toBe("ws://daemon.test/app/ws");
    expect(socket.protocols).toEqual([DEFLATE_PROTOCOL, PROTOCOL]);
    expect(socket.binaryType).toBe("arraybuffer");
    socket.open(DEFLATE_PROTOCOL);
    const daemon = await connected;
    expect(daemon.health).toEqual(Uint8Array.of(7));
    daemon.send(Uint8Array.of(1, 2));
    expect(socket.sent).toEqual([Uint8Array.of(1, 2)]);
  });

  it("a socket that does not open in time is closed and the connect rejects", async () => {
    stubBrowser();
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const { handlers, connected, socket } = await connecting();
    expect(vi.getTimerCount()).toBe(1);
    vi.advanceTimersByTime(5000);
    expect(socket.closes).toBe(1);
    socket.closedByServer(1006, "timed out");
    await expect(connected).rejects.toThrow("timed out");
    socket.open(PROTOCOL);
    expect(socket.closes).toBe(2);
    expect(handlers.closed).not.toHaveBeenCalled();
  });

  it("clears the connect timeout once the socket opens", async () => {
    stubBrowser();
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const { connected, socket } = await connecting();
    socket.open(PROTOCOL);
    await connected;
    expect(vi.getTimerCount()).toBe(0);
    vi.advanceTimersByTime(10_000);
    expect(socket.closes).toBe(0);
  });

  it("a close before open rejects the connect instead of reporting closed", async () => {
    stubBrowser();
    const { handlers, connected, socket } = await connecting();
    socket.closedByServer(1002, "refused");
    await expect(connected).rejects.toThrow("refused");
    expect(handlers.closed).not.toHaveBeenCalled();
  });

  it("a plain-protocol socket delivers frames unchanged", async () => {
    stubBrowser();
    const { handlers, connected, socket } = await connecting();
    socket.open(PROTOCOL);
    await connected;
    socket.deliver(Uint8Array.of(1, 2, 3));
    socket.onmessage?.({ data: "text" });
    expect(handlers.message.mock.calls).toEqual([[Uint8Array.of(1, 2, 3)]]);
  });

  it("a deflate socket inflates each message of its stream in order", async () => {
    stubBrowser();
    const { handlers, connected, socket } = await connecting();
    socket.open(DEFLATE_PROTOCOL);
    await connected;
    const messages = [Uint8Array.of(9, 9, 9, 9), Uint8Array.of(9, 9, 9, 9, 1)];
    for (const segment of await segments(messages)) socket.deliver(segment);
    expect(handlers.message.mock.calls).toEqual(messages.map((message) => [message]));
  });

  it("a corrupt compressed frame reports closed and stops delivering", async () => {
    stubBrowser();
    const { handlers, connected, socket } = await connecting();
    socket.open(DEFLATE_PROTOCOL);
    await connected;
    socket.deliver(Uint8Array.of(0xff, 0xff, 0xff));
    expect(handlers.closed).toHaveBeenCalledTimes(1);
    expect(handlers.closed.mock.calls[0]![0]).toMatch(/^compressed stream failed/);
    expect(socket.closes).toBe(1);
    socket.closedByServer(1000, "bye");
    const [good] = await segments([Uint8Array.of(1)]);
    socket.deliver(good!);
    expect(handlers.closed).toHaveBeenCalledTimes(1);
    expect(handlers.message).not.toHaveBeenCalled();
  });

  it("events after close are dropped and closed is reported once", async () => {
    stubBrowser();
    const { handlers, connected, socket } = await connecting();
    socket.open(PROTOCOL);
    const daemon = await connected;
    socket.closedByServer(1001, "going away");
    socket.onerror?.();
    socket.deliver(Uint8Array.of(1));
    expect(handlers.closed.mock.calls).toEqual([["going away"]]);
    expect(handlers.message).not.toHaveBeenCalled();
    daemon.send(Uint8Array.of(2));
    expect(socket.sent).toEqual([]);
  });
});
