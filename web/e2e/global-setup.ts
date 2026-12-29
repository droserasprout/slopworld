// Owns the run-wide Vite server and the router between its daemon proxy and the
// daemons of the spec files that run now (daemon.ts starts one per file).

import { spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { once } from "node:events";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { createServer as createHttpServer } from "node:http";
import { connect, createServer as createTcpServer, type Socket } from "node:net";
import { join, resolve } from "node:path";
import { promisify } from "node:util";
import { freePort, loopback, ready, type Service, start, stop } from "./daemon";

const clientDir = resolve(import.meta.dirname, "..");
const repoDir = resolve(clientDir, "..");

/**
 * Vite proxies every spec file to this one address. The proxy keeps the browser's Host
 * header, whose port names the front (daemon.ts) the page came through, and so its daemon.
 */
async function startRouter(socketPath: string) {
  const daemons = new Map<string, number>();
  const open = new Set<Socket>();
  const track = (socket: Socket) => {
    open.add(socket);
    socket.on("error", () => undefined);
    socket.on("close", () => open.delete(socket));
  };
  const forwarder = createTcpServer((client) => {
    track(client);
    let head = Buffer.alloc(0);
    const sniff = (chunk: Buffer) => {
      head = Buffer.concat([head, chunk]);
      if (!head.includes("\r\n\r\n")) return;
      client.off("data", sniff).pause();
      const front = /\r\nhost:[^\r]*:(\d+)\r\n/i.exec(head.toString("latin1"))?.[1];
      const port = daemons.get(front ?? "");
      if (port === undefined) {
        client.destroy();
        return;
      }
      const upstream = connect(port, loopback);
      track(upstream);
      client.on("close", () => upstream.destroy());
      upstream.on("close", () => client.destroy());
      upstream.write(head);
      client.pipe(upstream).pipe(client);
    };
    client.on("data", sniff);
  });
  await once(forwarder.listen(0, loopback), "listening");
  const address = forwarder.address();
  if (!address || typeof address === "string") throw new Error("Expected a TCP port");
  const control = createHttpServer((request, response) => {
    const [, front, port] = /^\/route\/(\d+)\/(\d+)$/.exec(request.url ?? "") ?? [];
    if (request.method !== "POST" || front === undefined) {
      response.writeHead(404).end();
      return;
    }
    daemons.set(front, Number(port));
    response.writeHead(204).end();
  });
  await once(control.listen(socketPath), "listening");
  return {
    url: `http://${loopback}:${address.port}`,
    close: async () => {
      for (const socket of open) socket.destroy();
      await Promise.all([forwarder, control].map((server) => promisify(server.close.bind(server))()));
    },
  };
}

/** Where `just daemon-build` leaves slopd: Cargo runs in slopd/, which anchors a relative target directory. */
function builtDaemon(): string {
  const { CARGO_TARGET_DIR: target, BUILD: mode } = process.env;
  const directory = target ? resolve(repoDir, "slopd", target) : resolve(repoDir, "target");
  return join(directory, mode ?? "debug", "slopd");
}

export default async function setup() {
  const suppliedBinary = process.env.SLOPWORLD_E2E_SLOPD;
  const binary = suppliedBinary ? resolve(clientDir, suppliedBinary) : builtDaemon();
  if (!suppliedBinary) {
    const build = spawn("just", ["daemon-build"], { cwd: repoDir, stdio: "inherit" });
    const [code] = await once(build, "exit");
    if (code !== 0) throw new Error("just daemon-build failed");
  }

  const root = await mkdtemp("/tmp/slopweb-e2e-run-");
  // Every spec daemon accepts this token, so the proxy's one header fits them all.
  const token = randomBytes(32).toString("hex");
  let router: Awaited<ReturnType<typeof startRouter>> | undefined;
  let vite: Service | undefined;

  async function cleanup() {
    try {
      await stop(vite);
      await router?.close();
    } finally {
      await rm(root, { recursive: true, force: true });
    }
  }

  try {
    const routerSocket = join(root, "router.sock");
    router = await startRouter(routerSocket);
    const endpoint = join(root, "endpoint.toml");
    await writeFile(endpoint, `url = "${router.url}"\ntoken = "${token}"\n`, { mode: 0o600 });
    const vitePort = await freePort();
    const url = `http://${loopback}:${vitePort}`;
    const viteEnv = {
      PATH: process.env.PATH,
      LANG: "C.UTF-8",
      HOME: root,
      SLOPWORLD_E2E_VITE_CACHE: join(root, "vite"),
      SLOPWORLD_ENDPOINT: endpoint,
      SLOPWORLD_PORT: String(vitePort),
    };
    const preview = !!process.env.SLOPWORLD_E2E_PREVIEW;
    if (preview) {
      const build = spawn(
        process.execPath,
        ["node_modules/vite/bin/vite.js", "build", "--config", "e2e/vite.config.ts"],
        {
          cwd: clientDir,
          env: viteEnv,
          stdio: "inherit",
        },
      );
      const [code] = await once(build, "exit");
      if (code !== 0) throw new Error("vite build failed");
    }
    vite = start(
      process.execPath,
      ["node_modules/vite/bin/vite.js", ...(preview ? ["preview"] : []), "--config", "e2e/vite.config.ts"],
      viteEnv,
      clientDir,
    );
    await ready(vite, url);
    process.env.SLOPWORLD_E2E_VITE_PORT = String(vitePort);
    process.env.SLOPWORLD_E2E_SLOPD_BINARY = binary;
    process.env.SLOPWORLD_E2E_TOKEN = token;
    process.env.SLOPWORLD_E2E_ROUTER = routerSocket;
    return cleanup;
  } catch (error) {
    await cleanup().catch((cleanupError: unknown) => console.error("E2E cleanup:", cleanupError));
    throw error;
  }
}
