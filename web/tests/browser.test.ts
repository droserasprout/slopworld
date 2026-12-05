import { afterEach, describe, expect, it, vi } from "vitest";
import { BrowserTransport } from "../src/transport/browser";

describe("browser transport", () => {
  afterEach(() => vi.unstubAllGlobals());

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

  it("does not open a socket after a failed authentication check", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response(null, { status: 401 })),
    );
    const socket = vi.fn();
    vi.stubGlobal("WebSocket", socket);

    const transport = new BrowserTransport();
    await expect(transport.connect({ message: vi.fn(), closed: vi.fn() })).rejects.toThrow("HTTP 401");
    expect(socket).not.toHaveBeenCalled();
  });
});
