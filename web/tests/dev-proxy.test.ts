import type { IncomingMessage } from "node:http";
import { userInfo } from "node:os";
import { afterEach, describe, expect, it, vi } from "vitest";
import config, { daemonProxy, endpointPath, isLoopback, refuseProxied, refuseUpgrade } from "../vite.config";

function request(url: string, headers: Record<string, string>): IncomingMessage {
  return { url, headers: { host: "127.0.0.1:1420", ...headers } } as unknown as IncomingMessage;
}

const fetchHeaders = { "sec-fetch-site": "same-origin", "sec-fetch-dest": "empty", "sec-fetch-mode": "cors" };

describe("dev proxy endpoint", () => {
  it("prefers the client's variable, then follows slopctl's rules", () => {
    const local = "/home/test/.config/slopworld/endpoints/local.toml";
    for (const [env, path] of [
      [{}, local],
      [{ XDG_CONFIG_HOME: "/xdg" }, "/xdg/slopworld/endpoints/local.toml"],
      // An empty or relative XDG directory must not select a file in the working directory.
      [{ XDG_CONFIG_HOME: "" }, local],
      [{ XDG_CONFIG_HOME: "xdg" }, local],
      [{ SLOPD_CONFIG_ROOT: "~/cfg", XDG_CONFIG_HOME: "/xdg" }, "/home/test/cfg/endpoints/local.toml"],
      [{ SLOPD_ENDPOINT: "/moved.toml", SLOPD_CONFIG_ROOT: "/cfg" }, "/moved.toml"],
      [{ SLOPWORLD_ENDPOINT: "~/other.toml", SLOPD_ENDPOINT: "/moved.toml" }, "/home/test/other.toml"],
      // `link/..` is the parent of the link's target, so it must reach the file system as written.
      [{ SLOPD_CONFIG_ROOT: "/link/.." }, "/link/../endpoints/local.toml"],
      [{ SLOPD_CONFIG_ROOT: "~/link/.." }, "/home/test/link/../endpoints/local.toml"],
      [{ XDG_CONFIG_HOME: "/link/.." }, "/link/../slopworld/endpoints/local.toml"],
    ] as const) {
      expect(endpointPath({ HOME: "/home/test", ...env }), JSON.stringify(env)).toBe(path);
    }
  });
});

describe("dev proxy endpoint without a usable HOME", () => {
  afterEach(() => vi.unstubAllEnvs());

  it.each(["", undefined])("falls back to the account's home for HOME=%j", (home) => {
    vi.stubEnv("HOME", home);
    const account = userInfo().homedir;
    expect(endpointPath({ HOME: home })).toBe(`${account}/.config/slopworld/endpoints/local.toml`);
    expect(endpointPath({ HOME: home, SLOPD_ENDPOINT: "~/moved.toml" })).toBe(`${account}/moved.toml`);
  });
});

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

  describe("WebSocket upgrades, which skip Vite's host check and the guard middleware", () => {
    const upgrade = (host: string | undefined, origin?: string) =>
      ({
        url: "/ws",
        headers: { ...(host === undefined ? {} : { host }), ...(origin === undefined ? {} : { origin }) },
      }) as unknown as IncomingMessage;

    it("admits the client's own socket on loopback and allowed names, and native clients", () => {
      expect(refuseUpgrade(upgrade("127.0.0.1:1420", "http://127.0.0.1:1420"), [])).toBeUndefined();
      expect(refuseUpgrade(upgrade("localhost:1420", "http://localhost:1420"), [])).toBeUndefined();
      expect(refuseUpgrade(upgrade("[::1]:1420", "http://[::1]:1420"), [])).toBeUndefined();
      expect(refuseUpgrade(upgrade("100.64.0.1:1420", "http://100.64.0.1:1420"), [])).toBeUndefined();
      expect(refuseUpgrade(upgrade("127.0.0.1:1420"), [])).toBeUndefined();
      // A `tailscale serve` front: an HTTPS origin on a name listed in SLOPWORLD_ALLOWED_HOSTS.
      const tailnet = ["box.tail1234.ts.net"];
      expect(refuseUpgrade(upgrade("box.tail1234.ts.net", "https://box.tail1234.ts.net"), tailnet)).toBeUndefined();
      expect(refuseUpgrade(upgrade("a.box.ts.net", "https://a.box.ts.net"), [".box.ts.net"])).toBeUndefined();
    });

    it("refuses a DNS-rebound name even when its page's Origin matches it", () => {
      const host = "rebind.attacker.example:1420";
      expect(refuseUpgrade(upgrade(host, `http://${host}`), [])).toBeDefined();
      expect(refuseUpgrade(upgrade(host), [])).toBeDefined();
      expect(refuseUpgrade(upgrade("evil.box.ts.net", "https://evil.box.ts.net"), ["box.ts.net"])).toBeDefined();
      expect(refuseUpgrade(upgrade(undefined, "http://127.0.0.1:1420"), [])).toBeDefined();
    });

    it("refuses other origins on an allowed host", () => {
      expect(refuseUpgrade(upgrade("127.0.0.1:1420", "http://localhost:3000"), [])).toBeDefined();
      expect(refuseUpgrade(upgrade("127.0.0.1:1420", "null"), [])).toBeDefined();
    });

    it("guards the proxied socket with a bypass and forwards no Origin to the daemon", async () => {
      const socket = daemonProxy({ url: "http://127.0.0.1:7718", token: "ROOT" }, [])["/ws"]!;
      expect(socket.ws).toBe(true);
      const bypass = (host: string, origin: string) =>
        socket.bypass!(upgrade(host, origin), undefined, socket) as unknown as Promise<unknown> | unknown;
      expect(await bypass("rebind.attacker.example:1420", "http://rebind.attacker.example:1420")).toBe(false);
      expect(await bypass("127.0.0.1:1420", "http://127.0.0.1:1420")).toBeUndefined();

      let onRequest: ((request: unknown) => void) | undefined;
      socket.configure!(
        { on: (_: string, listener: (request: unknown) => void) => (onRequest = listener) } as never,
        socket,
      );
      const sent = new Map([["origin", "http://127.0.0.1:1420"]]);
      onRequest!({
        setHeader: (name: string, value: string) => sent.set(name, value),
        removeHeader: (name: string) => sent.delete(name),
      });
      expect(Object.fromEntries(sent)).toEqual({ "x-slop-token": "ROOT" });
    });
  });
});
