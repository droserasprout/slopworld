import type { IncomingMessage } from "node:http";
import { describe, expect, it } from "vitest";
import config, { isLoopback, refuseProxied } from "../vite.config";

function request(url: string, headers: Record<string, string>): IncomingMessage {
  return { url, headers: { host: "127.0.0.1:1420", ...headers } } as unknown as IncomingMessage;
}

const fetchHeaders = { "sec-fetch-site": "same-origin", "sec-fetch-dest": "empty", "sec-fetch-mode": "cors" };

describe("dev proxy admission", () => {
  it("keeps Vite's CORS off so other localhost pages cannot read proxied replies", () => {
    expect(config.server?.cors).toBe(false);
  });

  it("admits the client's own fetches, media and fonts, and non-browser probes", () => {
    expect(refuseProxied(request("/api/health", fetchHeaders))).toBeUndefined();
    expect(refuseProxied(request("/api/config", { ...fetchHeaders, origin: "http://127.0.0.1:1420" }))).toBeUndefined();
    expect(
      refuseProxied(request("/media/radio?x=1", { "sec-fetch-site": "same-origin", "sec-fetch-dest": "audio" })),
    ).toBeUndefined();
    expect(
      refuseProxied(request("/api/fonts/abc", { "sec-fetch-site": "same-origin", "sec-fetch-dest": "font" })),
    ).toBeUndefined();
    expect(refuseProxied(request("/api/health", {}), true)).toBeUndefined();
    expect(refuseProxied(request("/assets/app.js", { "sec-fetch-site": "cross-site" }))).toBeUndefined();
  });

  it("refuses pings and paths that Vite proxies under the bare prefixes", () => {
    expect(
      refuseProxied(request("/api/sessions/x/stop", { ...fetchHeaders, "sec-fetch-mode": "no-cors" })),
    ).toBeDefined();
    const image = { "sec-fetch-site": "same-origin", "sec-fetch-dest": "image" };
    for (const url of ["/api?x=1", "/api%2Fconfig", "/apix", "/media?x", "/mediax"]) {
      expect(refuseProxied(request(url, image)), url).toBeDefined();
    }
  });

  it("fails closed without Fetch Metadata off loopback, except for the client's own proof", () => {
    // Browsers send no Fetch Metadata to a plain-http tailnet address.
    const tailnet = (url: string, headers: Record<string, string>, method = "GET") =>
      refuseProxied(
        { url, method, headers: { host: "100.64.0.1:1420", ...headers } } as unknown as IncomingMessage,
        false,
      );
    expect(tailnet("/api/config", {})).toBeDefined();
    expect(tailnet("/api/highlight/themes?command=bat", { referer: "https://evil.example/" })).toBeDefined();
    expect(tailnet("/media/radio", { referer: "http://100.64.0.2:1420/" })).toBeDefined();
    expect(tailnet("/api/fonts/abc", { referer: "http://100.64.0.1:1420/" }, "POST")).toBeDefined();
    expect(tailnet("/api/config", { "content-type": "application/x-protobuf" })).toBeUndefined();
    expect(tailnet("/media/radio?x=1", { referer: "http://100.64.0.1:1420/" })).toBeUndefined();
    expect(tailnet("/api/fonts/abc", { referer: "http://100.64.0.1:1420/" })).toBeUndefined();
    // On loopback a header-less probe still passes, but a browser-like request does not.
    expect(refuseProxied(request("/api/health", {}), true)).toBeUndefined();
    expect(refuseProxied(request("/api/health", { referer: "http://localhost:3000/" }), true)).toBeDefined();
    expect(isLoopback("127.0.0.1") && isLoopback("localhost") && isLoopback("[::1]")).toBe(true);
    expect(isLoopback("0.0.0.0") || isLoopback("100.64.0.1")).toBe(false);
  });

  it("refuses other origins and subresource or navigation loads before the token is added", () => {
    expect(refuseProxied(request("/api/config", { ...fetchHeaders, origin: "http://localhost:3000" }))).toBeDefined();
    expect(refuseProxied(request("/api/config", { origin: "null" }))).toBeDefined();
    expect(refuseProxied(request("/api/config", { "sec-fetch-site": "same-site" }))).toBeDefined();
    expect(refuseProxied(request("/api/config", { "sec-fetch-site": "cross-site" }))).toBeDefined();
    expect(
      refuseProxied(
        request("/api/highlight/themes?command=bat", { "sec-fetch-site": "same-origin", "sec-fetch-dest": "image" }),
      ),
    ).toBeDefined();
    expect(
      refuseProxied(request("/api/config", { "sec-fetch-site": "same-origin", "sec-fetch-dest": "document" })),
    ).toBeDefined();
    expect(
      refuseProxied(request("/media/radio", { "sec-fetch-site": "same-origin", "sec-fetch-dest": "image" })),
    ).toBeDefined();
  });
});
