// Dev server and browser-mode daemon bridge.
//
// In a plain browser the page talks to same-origin `/api` and `/ws`; this proxy adds
// the daemon token so it never reaches page code. The Tauri shell does not use the
// proxy: its Rust side owns the credential and the daemon socket.
import { readFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import solid from "@solidjs/vite-plugin";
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

const daemon = endpoint();

export default defineConfig({
  plugins: [solid()],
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
    host: process.env.SLOPWORLD_HOST ?? "127.0.0.1",
    allowedHosts: process.env.SLOPWORLD_ALLOWED_HOSTS?.split(",") ?? [],
    port: Number(process.env.SLOPWORLD_PORT ?? 1420),
    strictPort: true,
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
  test: { environment: "node", include: ["tests/**/*.test.ts"] },
});
