// Owns one spec file's daemon: its data root, private tmux server, fixture checkout and shells.
// global-setup.ts owns the run-wide Vite server and routes its daemon proxy by the port of
// the front a page came through; each spec file has its own front.

import { execFile, spawn } from "node:child_process";
import { once } from "node:events";
import { access, mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { createServer as createHttpServer, request } from "node:http";
import { connect, createServer as createTcpServer, type Socket } from "node:net";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { promisify } from "node:util";
import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { ErrorSchema, ProjectSchema, RunReqSchema, SessionResultSchema } from "../src/protocol/gen/slopworld_pb";

const run = promisify(execFile);
export const loopback = "127.0.0.1";

export async function freePort(): Promise<number> {
  const server = createTcpServer();
  await once(server.listen(0, loopback), "listening");
  const address = server.address();
  await promisify(server.close.bind(server))();
  if (!address || typeof address === "string") throw new Error("Expected a TCP port");
  return address.port;
}

export function start(binary: string, args: string[], env: NodeJS.ProcessEnv, cwd: string) {
  const child = spawn(binary, args, { cwd, env, stdio: ["ignore", "pipe", "pipe"] });
  let log = "";
  for (const pipe of [child.stdout, child.stderr]) {
    pipe.on("data", (chunk) => {
      // Without a sound card, as in CI, ALSA prints pages that would push out the daemon's lines.
      const kept = String(chunk).replace(/^ALSA lib .*\n/gm, "");
      log = (log + kept).slice(-40_000);
    });
  }
  child.on("error", (error) => {
    log += String(error);
  });
  const closed = new Promise<void>((resolve) => child.once("close", () => resolve()));
  return { child, closed, log: () => log };
}

export type Service = ReturnType<typeof start>;

export async function stop(service: Service | undefined) {
  if (!service) return;
  const { child, closed } = service;
  // A daemon with active WebSockets may still be draining after SIGTERM.
  if (child.kill("SIGTERM")) {
    const force = setTimeout(() => child.kill("SIGKILL"), 15_000);
    try {
      await closed;
    } finally {
      clearTimeout(force);
    }
  } else {
    await closed;
  }
}

/**
 * Wait until `url` answers. `owned` must also hold when a 200 alone could come from
 * another process that took the port between `freePort()` and the service's own bind.
 */
export async function ready(
  service: Service,
  url: string,
  headers?: HeadersInit,
  owned: () => Promise<boolean> = async () => true,
) {
  // A cold Vite start on a busy host alone can take over 15 s.
  const deadline = Date.now() + 60_000;
  do {
    const { child } = service;
    if (!child.pid || child.exitCode !== null || child.signalCode !== null) break;
    try {
      const response = await fetch(url, { headers, signal: AbortSignal.timeout(5_000) });
      await response.body?.cancel();
      if (response.ok && (await owned())) return;
    } catch {
      // The child may still be starting.
    }
    await delay(50);
  } while (Date.now() < deadline);
  throw new Error(`Service never became ready at ${url}\n${service.log()}`);
}

/** A port of this spec file's own in front of the run's Vite server. */
async function startFront(vitePort: number) {
  const open = new Set<Socket>();
  const server = createTcpServer((client) => {
    const upstream = connect(vitePort, loopback);
    for (const socket of [client, upstream]) {
      open.add(socket);
      socket.on("error", () => undefined);
      socket.on("close", () => {
        open.delete(socket);
        client.destroy();
        upstream.destroy();
      });
    }
    client.pipe(upstream).pipe(client);
  });
  await once(server.listen(0, loopback), "listening");
  const address = server.address();
  if (!address || typeof address === "string") throw new Error("Expected a TCP port");
  return {
    port: address.port,
    close: async () => {
      for (const socket of open) socket.destroy();
      await promisify(server.close.bind(server))();
    },
  };
}

/** POST to a fixture control socket; any reply but 204 is an error. */
function post(socketPath: string, path: string): Promise<void> {
  return new Promise((resolve, reject) => {
    const req = request({ socketPath, method: "POST", path }, (response) => {
      response.setEncoding("utf8");
      let detail = "";
      response.on("data", (text: string) => {
        detail += text;
      });
      response.on("error", reject);
      response.on("end", () => {
        if (response.statusCode === 204) resolve();
        else reject(new Error(`${path} failed: HTTP ${response.statusCode} ${detail}`));
      });
    });
    req.on("error", reject);
    req.end();
  });
}

async function writeCheckout(checkout: string, env: NodeJS.ProcessEnv): Promise<string> {
  await mkdir(checkout);
  await run("git", ["init", "--quiet", checkout], { env, timeout: 30_000 });
  const editFile = join(checkout, "editable.txt");
  await writeFile(editFile, "original\nsecond line\n");
  // Markdown opens in the native reader; text files open in a code pane.
  await writeFile(join(checkout, "notes.md"), "# Notes\n\nE2E reader.\n");
  // A richer document and images for the native readers (readers.spec.ts).
  await mkdir(join(checkout, "docs"));
  await writeFile(
    join(checkout, "docs", "guide.md"),
    [
      "# Guide",
      "",
      "- [x] done task",
      "- [ ] open task",
      "  - nested item",
      "",
      "| Left | Right |",
      "|:-----|------:|",
      "| a | b |",
      "",
      "<details><summary>More</summary>",
      "",
      "Hidden body",
      "</details>",
      "",
      "<script>window.__pwned = 1</script>",
      "",
      '<img src="https://example.com/remote.png" alt="remote badge">',
      "",
      "![missing badge](https://example.com/missing.png)",
      "",
      '<svg width="300" height="40"><a xlink:href="https://example.com/svg-link"><text y="20">SVG link</text></a>' +
        '<image href="https://example.com/svg-image.png" width="1" height="1"/>' +
        '<filter id="f"><feImage href="https://example.com/fe.png"/></filter>' +
        '<rect width="1" height="1" fill="url(https://example.com/paint.svg#p)"/></svg>',
      "",
      '<img src="pixel.png" alt="mapped" usemap="#m"><map name="m">' +
        '<area shape="rect" coords="0,0,300,300" href="https://example.com/area" alt="area link"></map>',
      "",
      "![pixel](pixel.png) [Notes](../notes.md) [Top](#guide)",
      "",
      "```ts",
      "const x = 1;",
      "```",
      "",
    ].join("\n"),
  );
  await writeFile(join(checkout, "docs", "live.md"), "# Live\n");
  // Over the 8 MiB read limit: 90,000 numbered 100-byte lines.
  await writeFile(
    join(checkout, "docs", "huge.log"),
    Array.from({ length: 90_000 }, (_, i) => `${String(i + 1).padStart(6, "0")} ${"x".repeat(92)}\n`).join(""),
  );
  await writeFile(
    join(checkout, "docs", "pixel.png"),
    Buffer.from(
      "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==",
      "base64",
    ),
  );
  await writeFile(
    join(checkout, "docs", "shape.svg"),
    '<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="teal"/></svg>',
  );
  return editFile;
}

async function protobufPost(url: string, token: string, body: Uint8Array): Promise<[Response, Uint8Array]> {
  const response = await fetch(url, {
    method: "POST",
    headers: { "x-slop-token": token, "content-type": "application/x-protobuf" },
    body: Buffer.from(body),
    signal: AbortSignal.timeout(60_000),
  });
  return [response, new Uint8Array(await response.arrayBuffer())];
}

let currentLog: () => string = () => "";

/** The end of this spec file's daemon log, for the report of a failed test. */
export const daemonLog = () => currentLog();

/**
 * Start a daemon for one spec file and a front that reaches it through the run's Vite
 * server, and publish its fixture names in process.env. The returned function undoes all of it.
 */
export async function startSpecDaemon(): Promise<() => Promise<void>> {
  const binary = process.env.SLOPWORLD_E2E_SLOPD_BINARY!;
  const token = process.env.SLOPWORLD_E2E_TOKEN!;
  const router = process.env.SLOPWORLD_E2E_ROUTER!;
  const headers = { "x-slop-token": token };
  const root = await mkdtemp("/tmp/slopweb-e2e-");
  const config = join(root, "config");
  const env = {
    PATH: process.env.PATH,
    LANG: "C.UTF-8",
    HOME: root,
    XDG_CONFIG_HOME: join(root, "xdg-config"),
    XDG_DATA_HOME: join(root, "xdg-data"),
    XDG_CACHE_HOME: join(root, "xdg-cache"),
    XDG_STATE_HOME: join(root, "xdg-state"),
    SHELL: "/bin/sh",
    SLOPD_CONFIG_ROOT: config,
    SLOPD_DATA: join(root, "data"),
    SLOPD_CACHE: join(root, "cache"),
    SLOPD_ENDPOINT: join(root, "endpoint.toml"),
    SLOPD_TMUX_SOCKET: "e2e",
    TMUX_TMPDIR: root,
  };
  const tmux = (...args: string[]) => run("tmux", ["-L", "e2e", ...args], { env, timeout: 30_000 });
  const socket = join(root, "control.sock");
  let daemon: Service | undefined;
  let front: Awaited<ReturnType<typeof startFront>> | undefined;
  let daemonUrl = "";

  async function startDaemon() {
    // slopd publishes its endpoint only once it holds the port, so the file proves that
    // a healthy answer came from this daemon and not from one of the run's other spec
    // daemons, which share the token. A SIGKILLed daemon leaves the file behind.
    await rm(env.SLOPD_ENDPOINT, { force: true });
    daemon = start(binary, [], env, root);
    currentLog = daemon.log;
    const published = () =>
      access(env.SLOPD_ENDPOINT).then(
        () => true,
        () => false,
      );
    await ready(daemon, `${daemonUrl}/api/health`, headers, published);
  }

  // workspace.spec.ts stops and restarts this daemon through the socket.
  const control = createHttpServer(async (req, response) => {
    try {
      // A daemon that failed to stop or exited on its own must not wedge `/start` into a 409.
      const exited = daemon && (daemon.child.exitCode !== null || daemon.child.signalCode !== null);
      if (req.method === "POST" && req.url === "/stop") {
        try {
          await stop(daemon);
        } finally {
          daemon = undefined;
        }
      } else if (req.method === "POST" && req.url === "/start" && (!daemon || exited)) {
        await startDaemon();
      } else {
        response.writeHead(409).end();
        return;
      }
      response.writeHead(204).end();
    } catch (error) {
      response.writeHead(500).end(String(error));
    }
  });

  async function cleanup() {
    try {
      await front?.close();
      if (control.listening) await promisify(control.close.bind(control))();
      await stop(daemon);
      await tmux("kill-server").catch(() => undefined);
    } finally {
      // Shells write history on SIGHUP after kill-server returns; retry until they exit.
      await rm(root, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 });
    }
  }

  try {
    await mkdir(config);
    // Boot with an empty config on a private socket so slopd can adopt the server
    // directly, including on systems with a running systemd user manager.
    await tmux("-f", "/dev/null", "start-server", ";", "set-option", "-s", "exit-empty", "off");
    const port = await freePort();
    daemonUrl = `http://${loopback}:${port}`;
    await writeFile(join(config, "config.toml"), `[daemon]\nbind = "${loopback}:${port}"\ntoken = "${token}"\n`, {
      mode: 0o600,
    });
    // Commits from the Git tab need an identity in the daemon's home.
    await writeFile(join(root, ".gitconfig"), "[user]\n\tname = E2E\n\temail = e2e@example.invalid\n");
    const [, editFile] = await Promise.all([startDaemon(), writeCheckout(join(root, "checkout"), env)]);
    const project = create(ProjectSchema, { name: "E2E-Checkout", dir: join(root, "checkout") });
    const [projectResponse, projectReply] = await protobufPost(
      `${daemonUrl}/api/projects`,
      token,
      toBinary(ProjectSchema, project),
    );
    if (!projectResponse.ok) {
      throw new Error(`Creating the checkout fixture failed: ${fromBinary(ErrorSchema, projectReply).error}`);
    }
    const sessionNames: string[] = [];
    for (const [label, marker] of [
      ["E2E-Shell", "fixture-ready"],
      ["E2E-Other-Shell", "other-ready"],
    ]) {
      const shell = create(RunReqSchema, {
        host: true,
        label,
        command: `/bin/sh -c 'printf "%s\\n" ${marker}; PS1="e2e> "; export PS1; exec /bin/sh -i'`,
      });
      const [response, body] = await protobufPost(`${daemonUrl}/api/run`, token, toBinary(RunReqSchema, shell));
      if (!response.ok) {
        const detail = fromBinary(ErrorSchema, body).error;
        throw new Error(`Launching ${label} failed: HTTP ${response.status} ${detail}\n${daemon?.log()}`);
      }
      const reply = fromBinary(SessionResultSchema, body);
      if (!reply.ok || !reply.session) throw new Error(`Launching ${label} returned no session`);
      sessionNames.push(reply.session);
    }
    await once(control.listen(socket), "listening");
    front = await startFront(Number(process.env.SLOPWORLD_E2E_VITE_PORT));
    await post(router, `/route/${front.port}/${port}`);
    process.env.SLOPWORLD_E2E_URL = `http://${loopback}:${front.port}`;
    process.env.SLOPWORLD_E2E_CONTROL = socket;
    process.env.SLOPWORLD_E2E_SESSION = sessionNames[0];
    process.env.SLOPWORLD_E2E_OTHER_SESSION = sessionNames[1];
    process.env.SLOPWORLD_E2E_EDIT_FILE = editFile;
    // The private tmux server is `tmux -L e2e` with TMUX_TMPDIR set to this root.
    process.env.SLOPWORLD_E2E_ROOT = root;
    return cleanup;
  } catch (error) {
    await cleanup().catch((cleanupError: unknown) => console.error("E2E cleanup:", cleanupError));
    throw error;
  }
}
