import { afterEach, describe, expect, it, vi } from "vitest";
import { describePairingEnd, pairAgain, pairingRefusal } from "../src/transport/pairing";

function stubPage(status: number, body = "proof-2") {
  const stored = new Map<string, string>();
  vi.stubGlobal("location", { href: "http://daemon.test/app/", host: "daemon.test" });
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => stored.get(key) ?? null,
    setItem: (key: string, value: string) => stored.set(key, value),
  });
  const request = vi.fn(async () => new Response(body, { status }));
  vi.stubGlobal("fetch", request);
  return { stored, request };
}

describe("pairing again in place", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("exchanges the code on the pair page's route, keeps the new proof for this path and reconnects", async () => {
    const { stored, request } = stubPage(200);
    const reconnect = vi.fn();
    expect(await pairAgain(" 123456 ", reconnect)).toBeNull();
    expect(request).toHaveBeenCalledWith(
      "pair/exchange",
      expect.objectContaining({ method: "POST", credentials: "same-origin", redirect: "error" }),
    );
    const body = (request.mock.calls[0] as unknown as [string, RequestInit])[1].body as URLSearchParams;
    expect(body.get("code")).toBe("123456");
    expect(stored.get("slopworld.browser-proof:/app/")).toBe("proof-2");
    expect(reconnect).toHaveBeenCalledOnce();
  });

  it("refuses a malformed code without asking the daemon", async () => {
    const { request } = stubPage(200);
    const reconnect = vi.fn();
    expect(await pairAgain("12345", reconnect)).toMatch("six digits");
    expect(await pairAgain("12a456", reconnect)).toMatch("six digits");
    expect(request).not.toHaveBeenCalled();
    expect(reconnect).not.toHaveBeenCalled();
  });

  it("explains a refused exchange and stays unpaired", async () => {
    for (const [status, text] of [
      [401, "wrong or expired"],
      [409, "Too many browsers"],
      [403, "cannot pair at daemon.test"],
      [503, "not reachable"],
      [500, "HTTP 500"],
    ] as const) {
      const { stored } = stubPage(status, "");
      const reconnect = vi.fn();
      expect(await pairAgain("123456", reconnect)).toContain(text);
      expect(pairingRefusal(status)).toContain(text);
      expect(stored.size).toBe(0);
      expect(reconnect).not.toHaveBeenCalled();
    }
  });

  it("reports an unreachable daemon", async () => {
    stubPage(200);
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => Promise.reject(new TypeError("offline"))),
    );
    expect(await pairAgain("123456", vi.fn())).toMatch("Could not reach");
  });

  it("names each cause the daemon reports", () => {
    expect(describePairingEnd("session-ended")).toMatch("expired");
    expect(describePairingEnd("proof-missing")).toMatch("storage");
    expect(describePairingEnd("unknown")).toMatch("no longer accepts");
  });
});
