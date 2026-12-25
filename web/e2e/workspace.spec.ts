import { execFile } from "node:child_process";
import { readFile, rm, writeFile } from "node:fs/promises";
import { request } from "node:http";
import { dirname, join } from "node:path";
import { promisify } from "node:util";
import { fromBinary } from "@bufbuild/protobuf";
import type { AppContext } from "../src/app/context";
import { ClientMessageSchema } from "../src/protocol/gen/slopworld_pb";
import {
  cleaned,
  expect,
  type Locator,
  openClient,
  openHostShell,
  type Page,
  runPaletteCommand,
  test,
} from "./fixtures";

declare global {
  interface Window {
    terminalRows: WeakMap<HTMLCanvasElement, Map<number, string>>;
  }
}

const shellName = "E2E-Shell";
const otherShellName = "E2E-Other-Shell";

test.beforeEach(async ({ page }) => {
  page.on("websocket", (socket) => {
    if (new URL(socket.url()).pathname === "/ws") {
      socket.on("socketerror", (error) => console.error(error));
    }
  });
  page.on("response", async (response) => {
    if (response.status() < 500 || response.request().resourceType() !== "script") return;
    const detail = await response.text().catch(() => "");
    console.error(`HTTP ${response.status()} ${response.url()}\n${detail.slice(0, 1200)}`);
  });
  await page.addInitScript(() => {
    // The renderer paints text into a layer canvas (offscreen when available) and copies
    // that layer onto the visible `.terminal-canvas`. Record text per painted canvas and
    // link each visible canvas to the layer last drawn onto it.
    type AnyCanvas = HTMLCanvasElement | OffscreenCanvas;
    const painted = new WeakMap<AnyCanvas, Map<number, string>>();
    const shown = new WeakMap<HTMLCanvasElement, AnyCanvas>();
    window.terminalRows = {
      get: (canvas: HTMLCanvasElement) => painted.get(shown.get(canvas) ?? canvas),
    } as WeakMap<HTMLCanvasElement, Map<number, string>>;
    const contexts = [CanvasRenderingContext2D, globalThis.OffscreenCanvasRenderingContext2D].filter(Boolean);
    for (const Context of contexts) {
      const proto = Context.prototype as CanvasRenderingContext2D;
      const fillText = proto.fillText;
      proto.fillText = function (text, x, y, maxWidth) {
        fillText.call(this, text, x, y, maxWidth);
        const transform = this.getTransform();
        const col = transform.a * x + transform.e;
        const baseline = Math.round(transform.d * y + transform.f);
        let rows = painted.get(this.canvas);
        if (!rows) {
          rows = new Map();
          painted.set(this.canvas, rows);
        }
        // The renderer paints runs or single glyphs. Track text drawn from the
        // left edge so a prompt containing "echo hi" cannot satisfy "hi".
        if (col === 0) rows.set(baseline, text);
        else rows.set(baseline, (rows.get(baseline) ?? "") + text);
      };
    }
    const drawImage = CanvasRenderingContext2D.prototype.drawImage;
    CanvasRenderingContext2D.prototype.drawImage = function (this: CanvasRenderingContext2D, ...args: unknown[]) {
      (drawImage as (...a: unknown[]) => void).apply(this, args);
      const source = args[0] as AnyCanvas;
      if (this.canvas.matches(".terminal-canvas") && painted.has(source)) shown.set(this.canvas, source);
    } as typeof drawImage;
  });
  await openClient(page);
});

async function expectTerminalLine(page: Page, text: string) {
  const canvas = page.locator(".pane-host:not(.hidden) canvas.terminal-canvas");
  await expect(canvas).toBeVisible();
  await expect
    .poll(() =>
      canvas.evaluate((element) => [...(window.terminalRows.get(element as HTMLCanvasElement)?.values() ?? [])]),
    )
    .toContain(text);
}

function sessionButton(page: Page, label: string) {
  return page
    .getByRole("tree", { name: "Agents" })
    .locator("[data-session]")
    .filter({
      has: page.getByText(label, { exact: true }),
    });
}

function terminalInput(page: Page) {
  return page.getByRole("textbox", { name: `Terminal input for ${process.env.SLOPWORLD_E2E_SESSION}` });
}

/** The text once it has stopped changing: the shell may still print its prompt below. */
async function settledText(locator: Locator): Promise<string> {
  let last = "";
  await expect
    .poll(
      async () => {
        const now = (await locator.textContent()) ?? "";
        const same = now === last;
        last = now;
        return same;
      },
      { intervals: [1_000] },
    )
    .toBe(true);
  return last;
}

async function openShell(page: Page): Promise<string> {
  await sessionButton(page, shellName).click();
  await expect(terminalInput(page)).toBeFocused();
  return expectShellResponds(page);
}

// Tests share the fixture shells, so earlier output may have scrolled any fixed line away.
async function expectShellResponds(page: Page): Promise<string> {
  const marker = `ready-${Date.now().toString(36)}`;
  const input = terminalInput(page);
  await input.pressSequentially(`echo ${marker}`);
  await input.press("Enter");
  await expectTerminalLine(page, marker);
  return marker;
}

async function paletteCommand(page: Page, command: string) {
  await page.keyboard.press("Control+Backquote");
  const palette = page.getByRole("dialog", { name: "Command palette" });
  const query = palette.getByRole("textbox");
  await expect(query).toBeFocused();
  await query.fill(command);
  await expect(palette.getByText(command, { exact: true })).toBeVisible();
  await query.press("Enter");
  await expect(palette).toBeHidden();
}

async function controlDaemon(action: "start" | "stop") {
  return new Promise<void>((resolve, reject) => {
    const req = request(
      {
        socketPath: process.env.SLOPWORLD_E2E_CONTROL!,
        method: "POST",
        path: `/${action}`,
      },
      (response) => {
        response.setEncoding("utf8");
        let detail = "";
        response.on("data", (text: string) => {
          detail += text;
        });
        response.on("error", reject);
        response.on("end", () => {
          if (response.statusCode === 204) resolve();
          else reject(new Error(`Daemon ${action} failed: HTTP ${response.statusCode} ${detail}`));
        });
      },
    );
    req.on("error", reject);
    req.setTimeout(90_000, () => req.destroy(new Error(`Daemon ${action} timed out`)));
    req.end();
  });
}

test("the shell lists sessions and types into a live terminal", async ({ page }) => {
  await expect(
    page.getByRole("button", { name: "Daemon status" }).getByRole("img", { name: "SlopWorld" }),
  ).toBeVisible();
  await expect(page.getByRole("navigation", { name: "Screens" })).toBeVisible();
  await expect(sessionButton(page, otherShellName)).toBeVisible();
  await openShell(page);

  const input = terminalInput(page);
  await input.pressSequentially("echo hi");
  await input.press("Enter");
  await expectTerminalLine(page, "hi");
});

test("the command palette splits a terminal right and closes the new pane", async ({ page }) => {
  await openShell(page);
  await paletteCommand(page, "Pane: Split right");

  const groups = page.locator(".split.row > .split-cell > .group");
  await expect(groups).toHaveCount(2);
  const first = await groups.nth(0).boundingBox();
  const second = await groups.nth(1).boundingBox();
  expect(second!.x).toBeGreaterThan(first!.x);

  // The split's new pane is focused; Close pane closes it.
  await runPaletteCommand(page, "Pane: Close pane");
  await expect(page.locator(".group")).toHaveCount(1);
  await expectTerminalLine(page, "fixture-ready");
});

for (const [item, direction, axis] of [
  ["Open beside", "row", "x"],
  ["Open below", "column", "y"],
] as const) {
  test(`the terminal menu's ${item} opens another session in a split`, async ({ page }) => {
    await openShell(page);
    await page.locator(".terminal-body").first().click({ button: "right" });
    await page.getByRole("menuitem", { name: item, exact: true }).hover();
    await page.getByRole("menuitem", { name: otherShellName, exact: true }).click();

    const groups = page.locator(`.split.${direction} > .split-cell > .group`);
    await expect(groups).toHaveCount(2);
    const first = await groups.nth(0).boundingBox();
    const second = await groups.nth(1).boundingBox();
    expect(second![axis]).toBeGreaterThan(first![axis]);
  });
}

test("splitting and closing panes keep the surviving terminal mounted where it was reading", async ({ page }) => {
  await openShell(page);
  const input = terminalInput(page);
  await input.pressSequentially("seq 300");
  await input.press("Enter");
  await expectTerminalLine(page, "300");
  await input.press("Shift+PageUp");
  const badge = page.getByRole("button", { name: /history/ });
  await expect(badge).toBeVisible();
  const reading = await settledText(badge);
  const canvas = page.locator(".terminal-canvas");
  await canvas.evaluate((element) => element.setAttribute("data-probe", "kept"));

  // The split moves the open group under a new split node; the close collapses it again.
  await paletteCommand(page, "Pane: Split right");
  await expect(page.locator(".group")).toHaveCount(2);
  await expect(page.locator(".terminal-canvas[data-probe=kept]")).toHaveCount(1);
  await runPaletteCommand(page, "Pane: Close pane");
  await expect(page.locator(".group")).toHaveCount(1);
  await expect(page.locator(".terminal-canvas[data-probe=kept]")).toHaveCount(1);
  await expect(badge).toHaveText(reading);
  await expect(input).toBeFocused();
});

test.describe("with reduced motion", () => {
  test.use({ contextOptions: { reducedMotion: "reduce" } });

  test("a sidebar pick moves the keyboard between terminals stacked in one group", async ({ page }) => {
    await openShell(page);
    // Dropped in the middle of a group, a session stacks there.
    await sessionButton(page, otherShellName).dragTo(page.locator(".group-body"));
    await expect(page.locator(".terminal-view")).toHaveCount(2);
    for (const name of [shellName, otherShellName, shellName]) {
      await sessionButton(page, name).click();
      await expect(page.getByRole("textbox", { name: `Terminal input for ${name}` })).toBeFocused();
    }
  });
});

test("the gear brings a Settings tab hidden behind a terminal forward instead of closing it", async ({ page }) => {
  const gear = page.getByRole("button", { name: "Settings", exact: true });
  const topName = page.locator(".topbar-context .topbar-name");
  await gear.click();
  await expect(topName).toHaveText("Settings");
  await sessionButton(page, shellName).click();
  await expect(terminalInput(page)).toBeFocused();
  await expect(page.locator(".settings-view")).toBeHidden();

  await gear.click();
  await expect(topName).toHaveText("Settings");
  await expect(page.locator(".settings-view")).toBeVisible();
  await gear.click();
  await expect(page.locator(".settings-view")).toHaveCount(0);
});

test("a terminal program reads the client's light or dark background", async ({ page }) => {
  await openShell(page);
  const input = terminalInput(page);
  const setMode = (mode: string) =>
    page.evaluate((value) => {
      const app = (globalThis as unknown as { slopApp: AppContext }).slopApp;
      app.services.preferences.set("shared", "colorMode", value);
    }, mode);
  // The 24-byte reply to OSC 11, as tmux gives it to the program in the pane.
  const query = `stty raw -echo; printf '\\033]11;?\\007'; head -c 24 | tr -dc 'a-z0-9:/'; stty sane; echo`;
  for (const [mode, background] of [
    ["light", "11rgb:ffff/ffff/ffff"],
    ["dark", null],
  ] as const) {
    await setMode(mode);
    await expect(page.locator("html")).toHaveAttribute("data-theme", mode);
    const color = await page
      .locator(".terminal-canvas")
      .first()
      .evaluate((el) => getComputedStyle(el).backgroundColor);
    const hex = color
      .match(/\d+/g)!
      .slice(0, 3)
      .map((part) => Number(part).toString(16).padStart(2, "0").repeat(2))
      .join("/");
    if (background) expect(`11rgb:${hex}`).toBe(background);
    await input.pressSequentially(query);
    await input.press("Enter");
    await expectTerminalLine(page, `11rgb:${hex}`);
  }
});

test("an open terminal resumes after the daemon restarts", async ({ page }) => {
  await openShell(page);
  await controlDaemon("stop");
  try {
    await expect(page.locator(".status")).toHaveClass(/\boffline\b/);
  } finally {
    await controlDaemon("start");
  }
  await expect(page.locator(".status")).toHaveText("connected");
  const input = terminalInput(page);
  await input.pressSequentially("echo reconnected");
  await input.press("Enter");
  await expectTerminalLine(page, "reconnected");
});

test("a terminal copies a selection and returns to live output from history", async ({ page }) => {
  const marker = await openShell(page);
  await page.evaluate(() => {
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText: async (text: string) => sessionStorage.setItem("terminal-copy", text) },
    });
  });

  const canvas = page.locator(".terminal-canvas");
  await canvas.click({ button: "right" });
  await page.getByRole("menuitem", { name: "Select all" }).click();
  const input = terminalInput(page);
  await input.press("Control+Shift+C");
  await expect.poll(() => page.evaluate(() => sessionStorage.getItem("terminal-copy"))).toContain(marker);

  await input.pressSequentially("seq 200");
  await input.press("Enter");
  await expectTerminalLine(page, "200");
  await input.press("Shift+PageUp");
  await expect(page.getByRole("button", { name: /history/ })).toBeVisible();

  // The history badge returns to live output.
  await page.getByRole("button", { name: /history/ }).click();
  await expect(page.getByRole("button", { name: /history/ })).toBeHidden();
});

test("a terminal closed while reading history reopens at the same place", async ({ page }) => {
  await openShell(page);
  const input = terminalInput(page);
  await input.pressSequentially("seq 300");
  await input.press("Enter");
  await expectTerminalLine(page, "300");
  await input.press("Shift+PageUp");
  await input.press("Shift+PageUp");
  const badge = page.getByRole("button", { name: /history/ });
  await expect(badge).toBeVisible();
  const reading = await settledText(badge);

  // Close the pane: the hub drops the subscription and keeps the reading position.
  await runPaletteCommand(page, "Pane: Close pane");
  await expect(terminalInput(page)).toHaveCount(0);
  await sessionButton(page, shellName).click();
  await expect(badge).toHaveText(reading);
  await badge.click();
  await expect(badge).toBeHidden();
});

test("Ctrl+click on a checkout path opens the file menu and views it at the line", async ({ page }) => {
  await openHostShell(page, "E2E-Checkout");
  const input = page.getByRole("textbox", { name: /^Terminal input for / });
  await expect(input).toBeFocused();
  const session = (await input.getAttribute("aria-label"))!.replace("Terminal input for ", "");
  try {
    await input.pressSequentially("printf 'editable.txt:2\\n'");
    await input.press("Enter");
    await expectTerminalLine(page, "editable.txt:2");

    const canvas = page.locator(".pane-host:not(.hidden) canvas.terminal-canvas");
    const y = await canvas.evaluate((element) => {
      const canvas = element as HTMLCanvasElement;
      const rows = window.terminalRows.get(canvas)!;
      const baseline = [...rows].find(([, text]) => text.startsWith("editable.txt:2"))![0];
      return (baseline * canvas.clientHeight) / canvas.height - 4;
    });
    await canvas.click({ position: { x: 4, y }, modifiers: ["Control"] });
    const menu = page.getByRole("menu");
    await expect(menu.getByRole("menuitem").first()).toHaveText("Focus");
    await expect(menu.getByRole("menuitem", { name: "View", exact: true })).toBeVisible();
    await expect(menu.getByRole("menuitem", { name: "Edit", exact: true })).toBeVisible();
    await expect(menu.getByRole("menuitem").last()).toHaveText("Copy path");
    await menu.getByRole("menuitem", { name: "View", exact: true }).click();
    await expect(page.locator(".reader-path:visible")).toContainText("editable.txt");
  } finally {
    // Leave no project shell behind: a saved one would autostart again on a daemon restart.
    await removeSession(page, session);
  }
});

/** Open a project shell of its own from Add › Host shell; returns its session name. */
async function openProjectShell(page: Page): Promise<string> {
  await openHostShell(page, "E2E-Checkout");
  const input = page.getByRole("textbox", { name: /^Terminal input for / });
  await expect(input).toBeFocused();
  return (await input.getAttribute("aria-label"))!.replace("Terminal input for ", "");
}

async function removeSession(page: Page, name: string) {
  await cleaned(await page.request.delete(`${process.env.SLOPWORLD_E2E_URL}/api/sessions/${name}`));
}

// Logs its size at start and on every SIGWINCH; "alt" runs it on the alternate screen.
const PROBE = String.raw`
import os, signal, sys, time
log = open(sys.argv[2], "a", buffering=1)
if sys.argv[1] == "alt":
    sys.stdout.write("\x1b[?1049h")
    sys.stdout.flush()
def size():
    c, r = os.get_terminal_size()
    return "%d %d" % (c, r)
signal.signal(signal.SIGWINCH, lambda *_: log.write("winch " + size() + "\n"))
log.write("start " + size() + "\n")
while True:
    time.sleep(1)
`;

test("a layout change asks the daemon to redraw, which nudges only alternate-screen panes", async ({ page }) => {
  const dir = dirname(process.env.SLOPWORLD_E2E_EDIT_FILE!);
  const script = join(dir, "winch-probe.py");
  const logs = { alt: join(dir, "winch-alt.log"), inline: join(dir, "winch-inline.log") };
  await writeFile(script, PROBE);
  const sent: string[] = [];
  page.on("websocket", (socket) =>
    socket.on("framesent", ({ payload }) => {
      if (typeof payload === "string") return;
      try {
        sent.push(fromBinary(ClientMessageSchema, payload).payload.case ?? "");
      } catch {
        /* not a client message */
      }
    }),
  );
  await page.reload();
  await expect(page.locator(".status")).toHaveText("connected");
  const shells: string[] = [];
  const read = async (kind: keyof typeof logs) =>
    (await readFile(logs[kind], "utf8").catch(() => "")).split("\n").filter(Boolean);
  try {
    for (const kind of ["alt", "inline"] as const) {
      const shell = await openProjectShell(page);
      shells.push(shell);
      const input = page.getByRole("textbox", { name: `Terminal input for ${shell}` });
      await input.pressSequentially(`python3 ${script} ${kind} ${logs[kind]}`);
      await input.press("Enter");
      // A fresh pane may still be fitting, so a resize can be logged before the start line.
      await expect.poll(async () => (await read(kind)).some((line) => /^start \d+ \d+$/.test(line))).toBe(true);
    }
    // Cover both terminals, so the sidebar toggle resizes neither of them itself.
    await paletteCommand(page, "Workspace: Open jukebox");
    await expect(page.locator(".pane-host:not(.hidden) canvas.terminal-canvas")).toHaveCount(0);
    // Covering a pane may resize it once more; wait until both probes are quiet.
    let last = "";
    let since = Date.now();
    await expect
      .poll(async () => {
        const now = JSON.stringify([await read("alt"), await read("inline")]);
        if (now !== last) since = Date.now();
        last = now;
        return Date.now() - since;
      })
      .toBeGreaterThan(3_000);
    const alt = await read("alt");
    const [, cols, rows] = alt.at(-1)!.split(" ").map(Number);
    const before = { alt: alt.length, inline: (await read("inline")).length };
    sent.length = 0;

    await paletteCommand(page, "View: Toggle Sidebar");
    await expect.poll(() => sent).toContain("redraw");
    // `nudge_redraw`: one column narrower, then back, so the application repaints.
    await expect
      .poll(async () => (await read("alt")).slice(before.alt))
      .toEqual([`winch ${cols! - 1} ${rows}`, `winch ${cols} ${rows}`]);
    // Inline applications reprint on resize, so they are left alone.
    await page.waitForTimeout(1_000);
    expect((await read("inline")).slice(before.inline)).toEqual([]);
  } finally {
    if (!(await page.getByRole("button", { name: "Filter projects" }).isVisible()))
      await paletteCommand(page, "View: Toggle Sidebar");
    for (const shell of shells) await removeSession(page, shell);
    for (const path of [script, logs.alt, logs.inline]) await rm(path, { force: true });
  }
});

test("a saved project shell starts again with the daemon when its tmux session is gone", async ({ page }) => {
  const shell = await openProjectShell(page);
  const tmux = (...args: string[]) =>
    promisify(execFile)("tmux", ["-L", "e2e", ...args], {
      env: { ...process.env, TMUX_TMPDIR: process.env.SLOPWORLD_E2E_ROOT! },
      timeout: 30_000,
    });
  const pid = async () => (await tmux("display-message", "-p", "-t", `=${shell}:`, "#{pane_pid}")).stdout.trim();
  try {
    const first = await pid();
    // A reboot loses tmux with the daemon: stop both, then start the daemon alone.
    await controlDaemon("stop");
    try {
      await expect(page.locator(".status")).toHaveClass(/\boffline\b/);
      await tmux("kill-session", "-t", `=${shell}`);
    } finally {
      await controlDaemon("start");
    }
    await expect(page.locator(".status")).toHaveText("connected");
    // Host tabs autostart by default (`autostart_host_terminals`).
    await expect.poll(async () => await pid().catch(() => ""), { timeout: 60_000 }).toMatch(/^\d+$/);
    expect(await pid()).not.toBe(first);
    const input = page.getByRole("textbox", { name: `Terminal input for ${shell}` });
    await expect(input).toBeVisible();
    await expect(page.getByRole("group", { name: `${shell} is stopped` })).toHaveCount(0);
  } finally {
    await removeSession(page, shell);
  }
});

test.describe("on a touchscreen", () => {
  test.use({ hasTouch: true });

  test("the long-press menu leaves the soft keyboard as it was", async ({ page }) => {
    await openShell(page);
    const box = (await page.locator(".terminal-body:visible").boundingBox())!;
    const point = { x: Math.round(box.x + box.width / 2), y: Math.round(box.y + box.height / 2) };
    const cdp = await page.context().newCDPSession(page);
    const menu = page.getByRole("menu");
    const openTouchMenu = async () => {
      await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [point] });
      const actions = page.getByRole("toolbar", { name: "Touch actions" });
      await expect(actions).toBeVisible();
      await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
      await actions.getByRole("button", { name: "Menu" }).tap();
      await expect(menu).toBeVisible();
    };

    // Keyboard up: the input keeps focus through the menu and after it.
    await expect(terminalInput(page)).toBeFocused();
    await openTouchMenu();
    await expect(terminalInput(page)).toBeFocused();
    await menu.getByRole("menuitem", { name: "Select all" }).tap();
    await expect(menu).toBeHidden();
    await expect(terminalInput(page)).toBeFocused();

    // Keyboard down: the menu and its items do not raise it.
    await page.locator(".topbar-button[aria-label='Settings']").focus();
    await openTouchMenu();
    await expect(terminalInput(page)).not.toBeFocused();
    // The keyboard changes only the height, which keeps the menu; turning the screen closes it.
    const { width, height } = page.viewportSize()!;
    await page.setViewportSize({ width, height: height - 200 });
    await page.waitForTimeout(200);
    await expect(menu).toBeVisible();
    await menu.getByRole("menuitem", { name: "Select all" }).tap();
    await expect(menu).toBeHidden();
    await expect(terminalInput(page)).not.toBeFocused();
    await openTouchMenu();
    await page.setViewportSize({ width: width - 100, height });
    await expect(menu).toBeHidden();
    await page.setViewportSize({ width, height });
  });
});
