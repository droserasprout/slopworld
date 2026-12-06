// Dev server and browser-mode daemon bridge.
//
// In a plain browser the page talks to same-origin `/api` and `/ws`; this proxy adds
// the daemon token so it never reaches page code. The Tauri shell does not use the
// proxy: its Rust side owns the credential and the daemon socket.
//
// The token is root. CORS stays off and `daemonProxyGuard` refuses cross-origin and
// subresource requests, but any process that reaches the port without a browser
// (a host-network agent, a tailnet peer) gets root: see README.md.
import { readFileSync } from "node:fs";
import type { IncomingMessage, ServerResponse } from "node:http";
import { homedir } from "node:os";
import { join } from "node:path";
import solid from "@solidjs/vite-plugin";
import type { Plugin } from "vite";
import { defineConfig } from "vitest/config";

interface Endpoint {
  url: string;
  token: string;
}

function endpoint(): Endpoint | null {
  const path =
    process.env.SLOPWORLD_ENDPOINT ??
    join(process.env.XDG_CONFIG_HOME ?? join(homedir(), ".config"), "slopworld/endpoints/local.toml");
  try {
    const text = readFileSync(path, "utf8");
    const url = /^\s*url\s*=\s*"([^"]+)"/m.exec(text)?.[1];
    const token = /^\s*token\s*=\s*"([^"]+)"/m.exec(text)?.[1];
    return url && token ? { url: url.replace(/\/+$/, ""), token } : null;
  } catch {
    return null;
  }
}

// Browser admission for the daemon proxy. The daemon cannot tell the client's own
// fetches from anything else the browser sends here, because the proxy adds the token.
// So this applies the daemon's cookie rule (`fetched_by_client` in
// `slopd/src/api/browser_auth.rs`) before the token is added. Browsers send no Fetch
// Metadata to a plain-http non-loopback origin (a tailnet IP), so a request without it
// needs the client's own proof: the API content type, or a same-origin Referer on an
// element load. Header-less non-browser requests (curl, the e2e readiness probe, an
// agent on the host) pass only while the server is bound to loopback.
// Vite's proxy matches these keys with `startsWith`, so the guard uses the same prefixes.
const PROXIED = ["/api", "/media"];
const HOST = process.env.SLOPWORLD_HOST ?? "127.0.0.1";
const CLIENT_CONTENT_TYPE = "application/x-protobuf";

function header(request: IncomingMessage, name: string): string | undefined {
  const value = request.headers[name];
  return Array.isArray(value) ? value[0] : value;
}

function elementDestinations(path: string): readonly string[] {
  if (path.startsWith("/media/")) return ["audio", "video"];
  if (path.startsWith("/api/fonts/")) return ["font"];
  return [];
}

function sameHost(url: string | undefined, request: IncomingMessage): boolean {
  if (url === undefined) return false;
  try {
    return new URL(url).host === header(request, "host");
  } catch {
    return false;
  }
}

export function isLoopback(host: string): boolean {
  const name = host.replace(/^\[|\]$/g, "");
  return name === "localhost" || name === "::1" || /^127\.\d+\.\d+\.\d+$/.test(name);
}

/** Why a proxied request must not receive the daemon token, or undefined to admit it. */
export function refuseProxied(request: IncomingMessage, loopbackBind = isLoopback(HOST)): string | undefined {
  const path = (request.url ?? "/").split("?")[0] ?? "/";
  if (!PROXIED.some((prefix) => path.startsWith(prefix))) return undefined;
  const origin = header(request, "origin");
  if (origin !== undefined && !sameHost(origin, request)) return "cross-origin request";
  const site = header(request, "sec-fetch-site");
  if (site !== undefined) {
    if (site !== "same-origin") return `${site} request`;
    const destination = header(request, "sec-fetch-dest");
    if (destination === "empty") {
      const mode = header(request, "sec-fetch-mode");
      return mode === "cors" || mode === "same-origin" ? undefined : `${mode ?? "unknown"} mode request`;
    }
    return destination !== undefined && elementDestinations(path).includes(destination)
      ? undefined
      : `${destination ?? "unknown"} request`;
  }
  // No Fetch Metadata: an older engine, a plain-http origin, or a non-browser client.
  if (header(request, "content-type")?.toLowerCase() === CLIENT_CONTENT_TYPE) return undefined;
  const method = request.method ?? "GET";
  const element = path.startsWith("/media/") || path.startsWith("/api/fonts/");
  if (element && (method === "GET" || method === "HEAD") && sameHost(header(request, "referer"), request)) {
    return undefined;
  }
  const browserLike = origin !== undefined || header(request, "referer") !== undefined;
  if (loopbackBind && !browserLike) return undefined;
  return "request without the client's proof";
}

function guard(request: IncomingMessage, response: ServerResponse, next: () => void): void {
  const refused = refuseProxied(request);
  if (refused === undefined) {
    next();
    return;
  }
  response.statusCode = 403;
  response.setHeader("content-type", "text/plain; charset=utf-8");
  response.end(`The dev proxy refuses this ${refused}.\n`);
}

/** Runs before Vite's own middlewares, so before its proxy adds the token. */
function daemonProxyGuard(): Plugin {
  return {
    name: "slopworld-daemon-proxy-guard",
    configureServer(server) {
      server.middlewares.use(guard);
    },
    configurePreviewServer(server) {
      server.middlewares.use(guard);
    },
  };
}

const daemon = endpoint();

export default defineConfig({
  plugins: [solid(), daemonProxyGuard()],
  // Page-relative asset URLs, so a proxy can serve the bundle below a path.
  base: "./",
  define: {
    __CLIENT_VERSION__: JSON.stringify(
      process.env.SLOPWORLD_BUILD_VERSION ??
        JSON.parse(readFileSync(new URL("./src-tauri/tauri.conf.json", import.meta.url), "utf8")).version,
    ),
  },
  clearScreen: false,
  server: {
    // Loopback by default. Binding elsewhere exposes a token-injecting proxy, so only
    // bind to a trusted interface (e.g. the tailnet address) and name the allowed hosts.
    host: HOST,
    allowedHosts: process.env.SLOPWORLD_ALLOWED_HOSTS?.split(",") ?? [],
    port: Number(process.env.SLOPWORLD_PORT ?? 1420),
    strictPort: true,
    // Vite's default CORS lets any localhost page read proxied replies.
    cors: false,
    // Behind an HTTPS front (e.g. `tailscale serve`), the HMR socket must use its port.
    hmr: process.env.SLOPWORLD_HMR_CLIENT_PORT
      ? { clientPort: Number(process.env.SLOPWORLD_HMR_CLIENT_PORT) }
      : undefined,
    proxy: daemon
      ? {
          "/api": {
            target: daemon.url,
            headers: { "x-slop-token": daemon.token },
          },
          // The radio relay the browser plays directly (jukebox local output).
          "/media": {
            target: daemon.url,
            headers: { "x-slop-token": daemon.token },
          },
          "/ws": {
            target: daemon.url.replace(/^http/, "ws"),
            ws: true,
            configure: (proxy) => {
              proxy.on("proxyReqWs", (request) => request.setHeader("x-slop-token", daemon.token));
            },
          },
        }
      : undefined,
  },
  build: {
    target: "es2022",
    // A live tank deployment rebuilds in place (`vite build --watch` behind SLOPD_WEB_DIR):
    // keep older hashed assets so open tabs can still load their lazy chunks.
    emptyOutDir: process.env.SLOPWORLD_KEEP_DIST ? false : undefined,
  },
  test: { environment: "node", include: ["tests/**/*.test.ts"], setupFiles: ["tests/setup.ts"] },
});
