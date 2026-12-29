// Dev server and browser-mode daemon bridge.
//
// In a plain browser the page talks to same-origin `/api` and `/ws`; this proxy adds
// the daemon token so it never reaches page code. The Tauri shell does not use the
// proxy: its Rust side owns the credential and the daemon socket.
//
// The token is root: any non-browser client that reaches the port gets root (README.md).
import { readFileSync } from "node:fs";
import type { IncomingMessage, ServerResponse } from "node:http";
import { userInfo } from "node:os";
import { isAbsolute } from "node:path";
import solid from "@solidjs/vite-plugin";
import type { Plugin, ProxyOptions } from "vite";
import { defineConfig } from "vitest/config";
import { hoverStyles } from "./hoverStyles";

export interface Endpoint {
  url: string;
  token: string;
}

/** Append without normalizing: `join` would drop the `..` after a symlink, which slopctl keeps. */
function under(base: string, path: string): string {
  return base === "" || base.endsWith("/") ? base + path : `${base}/${path}`;
}

/** The desktop shell's rule (`descriptor_path`, src-tauri/src/daemon.rs): the client's own variable, else slopctl's. */
export function endpointPath(env: NodeJS.ProcessEnv): string {
  // `homedir()` returns an empty HOME as it is; the account's own directory is what slopctl uses.
  const home = () => env.HOME || userInfo().homedir;
  const expand = (path: string) => (/^~(\/|$)/.test(path) ? under(home(), path.replace(/^~\/*/, "")) : path);
  const explicit = env.SLOPWORLD_ENDPOINT ?? env.SLOPD_ENDPOINT;
  if (explicit !== undefined) return expand(explicit);
  const xdg = env.XDG_CONFIG_HOME ?? "";
  const root = env.SLOPD_CONFIG_ROOT ?? under(isAbsolute(xdg) ? xdg : under(home(), ".config"), "slopworld");
  return under(expand(root), "endpoints/local.toml");
}

function endpoint(): Endpoint | null {
  try {
    const text = readFileSync(endpointPath(process.env), "utf8");
    const url = /^\s*url\s*=\s*"([^"]+)"/m.exec(text)?.[1];
    const token = /^\s*token\s*=\s*"([^"]+)"/m.exec(text)?.[1];
    return url && token ? { url: url.replace(/\/+$/, ""), token } : null;
  } catch {
    return null;
  }
}

// Browser admission: the daemon's cookie rule (`fetched_by_client`, browser_auth.rs) before the
// token is added. Keys match Vite's `startsWith`; header-less clients pass only on loopback.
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

/** Host names the dev server answers, as Vite's own HTTP host check decides them. */
function hostAllowed(host: string, allowedHosts: readonly string[]): boolean {
  let name: string;
  try {
    name = new URL(`http://${host}`).hostname;
  } catch {
    return false;
  }
  if (/^\[.*\]$/.test(name) || /^\d+\.\d+\.\d+\.\d+$/.test(name)) return true;
  if (name === "localhost" || name.endsWith(".localhost")) return true;
  return allowedHosts.some(
    (allowed) => allowed === name || (allowed.startsWith(".") && (allowed.slice(1) === name || name.endsWith(allowed))),
  );
}

/**
 * Admission for `/ws` upgrades. Vite's proxy handles them in the server's `upgrade` event,
 * which runs neither its host check nor `daemonProxyGuard`; only the proxy's `bypass`
 * sees them. Without this, a DNS-rebound page (its Origin matching its own Host) would
 * get a root socket. Host names follow Vite's rule; a browser's Origin must be that Host.
 */
export function refuseUpgrade(request: IncomingMessage, allowedHosts: readonly string[]): string | undefined {
  const host = header(request, "host");
  if (host === undefined || !hostAllowed(host, allowedHosts)) return `socket for host ${JSON.stringify(host ?? "")}`;
  const origin = header(request, "origin");
  if (origin !== undefined && !sameHost(origin, request)) return "cross-origin socket";
  return undefined;
}

const ALLOWED_HOSTS: readonly string[] = process.env.SLOPWORLD_ALLOWED_HOSTS?.split(",") ?? [];

/** The daemon routes, each with the root token; `/ws` admits through `refuseUpgrade`. */
export function daemonProxy(daemon: Endpoint, allowedHosts = ALLOWED_HOSTS): Record<string, ProxyOptions> {
  return {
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
      // Vite answers `false` with a 404 and closes the socket.
      bypass: (request) => (refuseUpgrade(request, allowedHosts) === undefined ? undefined : false),
      configure: (proxy) => {
        proxy.on("proxyReqWs", (request) => {
          request.setHeader("x-slop-token", daemon.token);
          // Admitted above. The daemon trusts a token socket's Origin only from loopback
          // or SLOPD_WEB_URL, which a `tailscale serve` front is neither, so send none.
          request.removeHeader("origin");
        });
      },
    },
  };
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
  css: { postcss: { plugins: [hoverStyles()] } },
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
    allowedHosts: [...ALLOWED_HOSTS],
    port: Number(process.env.SLOPWORLD_PORT ?? 1420),
    strictPort: true,
    // Vite's default CORS lets any localhost page read proxied replies.
    cors: false,
    // Behind an HTTPS front (e.g. `tailscale serve`), the HMR socket must use its port.
    hmr: process.env.SLOPWORLD_HMR_CLIENT_PORT
      ? { clientPort: Number(process.env.SLOPWORLD_HMR_CLIENT_PORT) }
      : undefined,
    proxy: daemon ? daemonProxy(daemon) : undefined,
  },
  build: {
    target: "es2022",
    // A live tank deployment rebuilds in place (`vite build --watch` behind SLOPD_WEB_DIR):
    // keep older hashed assets so open tabs can still load their lazy chunks.
    emptyOutDir: process.env.SLOPWORLD_KEEP_DIST ? false : undefined,
  },
  test: { environment: "node", include: ["tests/**/*.test.ts"], setupFiles: ["tests/setup.ts"] },
});
