import { beforeEach, describe, expect, it, vi } from "vitest";

const calls: { command: string; args: unknown; options?: { headers?: Record<string, string> } }[] = [];
const pending: { resolve: (value: unknown) => void }[] = [];

vi.mock("@tauri-apps/api/core", () => ({
  Channel: class {
    onmessage: ((payload: unknown) => void) | undefined;
  },
  invoke: (command: string, args: unknown, options?: { headers?: Record<string, string> }) => {
    calls.push({ command, args, options });
    if (command === "daemon_connect") return Promise.resolve({ id: 7, endpointIdentity: 1 });
    if (command === "daemon_http") return new Promise((resolve) => pending.push({ resolve }));
    return Promise.resolve(undefined);
  },
}));

const { TauriTransport } = await import("../src/transport/tauri");

async function connected() {
  const transport = new TauriTransport();
  await transport.connect({ message: () => undefined, closed: () => undefined });
  return transport;
}

describe("TauriTransport HTTP", () => {
  beforeEach(() => {
    calls.length = 0;
    pending.length = 0;
  });

  it("cancels the bridge request when the caller aborts", async () => {
    const transport = await connected();
    const abort = new AbortController();
    const reply = transport.http("POST", "/api/jukebox/recognize", undefined, false, undefined, abort.signal);
    const request = calls.find((call) => call.command === "daemon_http")!.options!.headers!["x-request"];
    expect(request).toBeDefined();
    abort.abort();
    expect(calls.at(-1)).toMatchObject({ command: "daemon_http_cancel", args: { id: Number(request) } });
    pending[0]!.resolve(new Uint8Array());
    await expect(reply).rejects.toThrow();
  });

  it("a reloaded page does not reuse the previous page's request IDs, which the bridge may still hold", async () => {
    const ids: string[] = [];
    for (let page = 0; page < 2; page++) {
      const transport = await connected();
      void transport.http("GET", "/api/health", undefined, false, undefined, new AbortController().signal);
      ids.push(calls.filter((call) => call.command === "daemon_http").at(-1)!.options!.headers!["x-request"]!);
    }
    expect(ids[0]).not.toBe(ids[1]);
    for (const id of ids) expect(Number.isSafeInteger(Number(id))).toBe(true);
  });

  it("sends uncancellable requests without an ID and never cancels after they settle", async () => {
    const transport = await connected();
    const plain = transport.http("GET", "/api/sessions");
    expect(calls.at(-1)!.options!.headers!["x-request"]).toBeUndefined();
    pending[0]!.resolve(new Uint8Array([1]));
    await expect(plain).resolves.toEqual(new Uint8Array([1]));

    const abort = new AbortController();
    const done = transport.http("GET", "/api/health", undefined, false, undefined, abort.signal);
    pending[1]!.resolve(new Uint8Array([2]));
    await expect(done).resolves.toEqual(new Uint8Array([2]));
    abort.abort();
    expect(calls.some((call) => call.command === "daemon_http_cancel")).toBe(false);
  });
});
