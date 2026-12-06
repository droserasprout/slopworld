// Owns the daemon, Vite and private tmux server for the whole Playwright run.

import { execFile, spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { once } from "node:events";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { createServer as createHttpServer } from "node:http";
import { createServer as createTcpServer } from "node:net";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { promisify } from "node:util";
import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { ErrorSchema, ProjectSchema, RunReqSchema, SessionResultSchema } from "../src/protocol/gen/slopworld_pb";

const run = promisify(execFile);
const clientDir = resolve(import.meta.dirname, "..");
const repoDir = resolve(clientDir, "..");
const loopback = "127.0.0.1";

async function freePort(): Promise<number> {
  const server = createTcpServer();
  await once(server.listen(0, loopback), "listening");
  const address = server.address();
  await promisify(server.close.bind(server))();
  if (!address || typeof address === "string") throw new Error("Expected a TCP port");
  return address.port;
}

function start(binary: string, args: string[], env: NodeJS.ProcessEnv) {
  const child = spawn(binary, args, { cwd: clientDir, env, stdio: ["ignore", "pipe", "pipe"] });
  let log = "";
  for (const pipe of [child.stdout, child.stderr]) {
    pipe.on("data", (chunk) => {
      log = (log + chunk).slice(-12_000);
    });
  }
  child.on("error", (error) => {
    log += String(error);
  });
  const closed = new Promise<void>((resolve) => child.once("close", () => resolve()));
  return { child, closed, log: () => log };
}

type Service = ReturnType<typeof start>;

async function stop(service: Service | undefined) {
  if (!service) return;
  const { child, closed } = service;
  // A daemon with active WebSockets may still be draining after SIGTERM.
  if (child.kill("SIGTERM")) {
    const force = setTimeout(() => child.kill("SIGKILL"), 1_500);
    try {
      await closed;
    } finally {
      clearTimeout(force);
    }
  } else {
    await closed;
  }
}

async function ready(service: Service, url: string, headers?: HeadersInit) {
  // A cold Vite start on a busy host alone can take over 15 s.
  const deadline = Date.now() + 60_000;
  do {
    const { child } = service;
    if (!child.pid || child.exitCode !== null || child.signalCode !== null) break;
    try {
      const response = await fetch(url, { headers, signal: AbortSignal.timeout(500) });
      await response.body?.cancel();
      if (response.ok) return;
    } catch {
      // The children may still be starting.
    }
    await delay(50);
  } while (Date.now() < deadline);
  throw new Error(`Service never became ready at ${url}\n${service.log()}`);
}

export default async function setup() {
  const suppliedBinary = process.env.SLOPWORLD_E2E_SLOPD;
  const binary = suppliedBinary
    ? resolve(clientDir, suppliedBinary)
    : resolve(repoDir, process.env.CARGO_TARGET_DIR ?? "target", "debug/slopd");
  if (!suppliedBinary) {
    const build = spawn("just", ["daemon-build"], { cwd: repoDir, stdio: "inherit" });
    const [code] = await once(build, "exit");
    if (code !== 0) throw new Error("just daemon-build failed");
  }

  const root = await mkdtemp("/tmp/slopweb-e2e-");
  const endpoint = join(root, "endpoint.toml");
  const socket = join(root, "control.sock");
  const config = join(root, "config");
  const token = randomBytes(32).toString("hex");
  const headers = { "x-slop-token": token };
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
    SLOPD_ENDPOINT: endpoint,
    SLOPD_TMUX_SOCKET: "e2e",
    TMUX_TMPDIR: root,
  };
  const tmux = (...args: string[]) => run("tmux", ["-L", "e2e", ...args], { env, timeout: 5_000 });
  let daemon: Service | undefined;
  let vite: Service | undefined;
  let daemonUrl: string;

  async function startDaemon() {
    daemon = start(binary, [], env);
    await ready(daemon, `${daemonUrl}/api/health`, headers);
  }

  const control = createHttpServer(async (request, response) => {
    try {
      // A daemon that failed to stop, or exited on its own, must not wedge every later
      // `/start` into a 409 that fails specs far from the cause.
      const exited = daemon && (daemon.child.exitCode !== null || daemon.child.signalCode !== null);
      if (request.method === "POST" && request.url === "/stop") {
        try {
          await stop(daemon);
        } finally {
          daemon = undefined;
        }
      } else if (request.method === "POST" && request.url === "/start" && (!daemon || exited)) {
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
      if (control.listening) await promisify(control.close.bind(control))();
      await Promise.all([stop(vite), stop(daemon)]);
      await tmux("kill-server");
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
    const daemonPort = await freePort();
    daemonUrl = `http://${loopback}:${daemonPort}`;
    await writeFile(join(config, "config.toml"), `[daemon]\nbind = "${loopback}:${daemonPort}"\ntoken = "${token}"\n`, {
      mode: 0o600,
    });
    await startDaemon();
    const checkout = join(root, "checkout");
    await mkdir(checkout);
    // Commits from the Git tab need an identity in the daemon's home.
    await writeFile(join(root, ".gitconfig"), "[user]\n\tname = E2E\n\temail = e2e@example.invalid\n");
    await run("git", ["init", "--quiet", checkout], { env, timeout: 5_000 });
    const editFile = join(checkout, "editable.txt");
    await writeFile(editFile, "original\nsecond line\n");
    // Markdown opens in the native reader; text files open in the host pager.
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
        // Addresses past the preview's policy: none may load or navigate.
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
    const project = await fetch(`${daemonUrl}/api/projects`, {
      method: "POST",
      headers: { ...headers, "content-type": "application/x-protobuf" },
      body: Buffer.from(toBinary(ProjectSchema, create(ProjectSchema, { name: "E2E-Checkout", dir: checkout }))),
      signal: AbortSignal.timeout(10_000),
    });
    const projectReply = new Uint8Array(await project.arrayBuffer());
    if (!project.ok) {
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
      const response = await fetch(`${daemonUrl}/api/run`, {
        method: "POST",
        headers: { ...headers, "content-type": "application/x-protobuf" },
        body: Buffer.from(toBinary(RunReqSchema, shell)),
        signal: AbortSignal.timeout(10_000),
      });
      const body = new Uint8Array(await response.arrayBuffer());
      if (!response.ok) {
        const detail = fromBinary(ErrorSchema, body).error;
        throw new Error(`Launching ${label} failed: HTTP ${response.status} ${detail}\n${daemon?.log()}`);
      }
      const reply = fromBinary(SessionResultSchema, body);
      if (!reply.ok || !reply.session) throw new Error(`Launching ${label} returned no session`);
      sessionNames.push(reply.session);
    }

    const vitePort = await freePort();
    const url = `http://${loopback}:${vitePort}`;
    // The daemon writes its descriptor before serving requests.
    const viteEnv = {
      ...env,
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
    );
    await ready(vite, `${url}/api/health`);
    await once(control.listen(socket), "listening");
    process.env.SLOPWORLD_E2E_URL = url;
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
