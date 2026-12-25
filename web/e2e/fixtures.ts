// The Playwright `test` every spec imports: page errors, console errors and
// STRICT_READ_UNTRACKED warnings fail the test (`strictReads: "report"` to annotate).

import { writeFile } from "node:fs/promises";
import { create, type DescMessage, fromBinary, type MessageInitShape, toBinary } from "@bufbuild/protobuf";
import {
  type APIRequestContext,
  type APIResponse,
  type BrowserContext,
  test as base,
  expect,
  type Page,
} from "@playwright/test";
import {
  ClientPreferencesSchema,
  ClientPreferencesUpdateSchema,
  TemplatesReplySchema,
} from "../src/protocol/gen/slopworld_pb";
import { daemonLog, startSpecDaemon } from "./daemon";

export type { APIRequestContext, Locator, Page } from "@playwright/test";
export { expect };

/** The daemon requires this content type on every API call, with or without a body. */
export const PROTOBUF = { "content-type": "application/x-protobuf" };

/** Request options that carry one protobuf message, plus any extra headers. */
export function protobuf<S extends DescMessage>(schema: S, value: MessageInitShape<S>, headers = {}) {
  return { headers: { ...PROTOBUF, ...headers }, data: Buffer.from(toBinary(schema, create(schema, value))) };
}

/** A cleanup must succeed or find the thing already gone; a silent failure hides a broken delete. */
export async function cleaned(response: APIResponse, ...tolerated: number[]): Promise<void> {
  const status = response.status();
  const body = await response.text();
  // The daemon answers a missing session, project or Library item with 400 and a message.
  const missing = ["no such session", "does not exist.", "no such library item"];
  const gone = status === 404 || (status === 400 && missing.some((text) => body.includes(text)));
  expect(response.ok() || gone || tolerated.includes(status), `${response.url()}: HTTP ${status} ${body}`).toBe(true);
}

export async function removeTemplate(request: APIRequestContext, name: string): Promise<void> {
  const base = process.env.SLOPWORLD_E2E_URL!;
  const listed = await request.get(`${base}/api/templates`);
  await cleaned(listed);
  const template = fromBinary(TemplatesReplySchema, await listed.body()).templates.find((each) => each.name === name);
  if (!template) return;
  const path = `${base}/api/templates/${encodeURIComponent(name)}?version=${template.version}`;
  await cleaned(await request.delete(path, { headers: PROTOBUF }));
}

export async function removeSession(request: APIRequestContext, name: string): Promise<void> {
  const base = process.env.SLOPWORLD_E2E_URL!;
  await cleaned(await request.post(`${base}/api/sessions/${name}/stop`, { headers: PROTOBUF }), 409);
  await cleaned(await request.delete(`${base}/api/sessions/${name}`, { headers: PROTOBUF }));
}

/** Load the client and wait until it has connected to the daemon. */
export async function openClient(page: Page): Promise<void> {
  await page.goto(process.env.SLOPWORLD_E2E_URL!);
  await expect(page.locator(".status")).toHaveText("connected");
}

/** Run a command by its palette label, such as "Pane: Close pane". */
export async function runPaletteCommand(page: Page, label: string): Promise<void> {
  await page.keyboard.press("Control+Backquote");
  const dialog = page.getByRole("dialog", { name: "Command palette" });
  await dialog.getByRole("textbox").fill(label);
  await dialog.getByText(label, { exact: true }).click();
}

/** Open the agent list's New menu in `project`; "~" is none. */
export async function openNew(page: Page, project: string): Promise<void> {
  const menu = page.getByRole("menu");
  await page.getByRole("button", { name: "New", exact: true }).click();
  await menu.getByRole("menuitem", { name: /^New in / }).click();
  await menu.getByRole("menuitemcheckbox", { name: new RegExp(`^${project}`) }).click();
  await expect(menu.getByRole("menuitem", { name: `New in ${project}`, exact: true })).toBeVisible();
}

/** New › Host shell in `project`. */
export async function openHostShell(page: Page, project: string): Promise<void> {
  await openNew(page, project);
  await page.getByRole("menuitem", { name: /^Host shell/ }).click();
}

export interface PageErrors {
  allow(pattern: RegExp): void;
}

/** Snapshot shared preferences; call the result in `finally` to restore them. */
export async function keepSharedPreferences(page: Page): Promise<() => Promise<void>> {
  const device = await page.evaluate(() =>
    JSON.parse(localStorage.getItem("slopworld.preferences.v1.device") ?? "null"),
  );
  expect(typeof device, "the app saved a device ID").toBe("string");
  const path = `${process.env.SLOPWORLD_E2E_URL!}/api/client/preferences/${encodeURIComponent(device)}`;
  const read = async () => fromBinary(ClientPreferencesSchema, await (await page.request.get(path)).body());
  const { sharedJson } = await read();
  return async () => {
    // A save from an open page may land in between: rebase on its revision and retry.
    await expect
      .poll(async () => {
        const current = await read();
        const update = create(ClientPreferencesUpdateSchema, { expectedRevision: current.revision, sharedJson });
        const response = await page.request.put(path, protobuf(ClientPreferencesUpdateSchema, update));
        return response.status();
      })
      .toBe(200);
  };
}

/**
 * `SLOPWORLD_E2E_STRESS=1` makes a hidden race likely to show: the page runs at a quarter of
 * its speed, and every API request waits up to a second, half of them before the daemon sees
 * it and half with the reply already made. A test that only passes on a fast machine fails here.
 */
const STRESS = !!process.env.SLOPWORLD_E2E_STRESS;
const STRESS_CPU_RATE = 4;
const STRESS_DELAY_MS = 1_000;

async function stressPage(page: Page): Promise<void> {
  // A page that closes at once has nothing left to slow down.
  const session = await page
    .context()
    .newCDPSession(page)
    .catch(() => undefined);
  await session?.send("Emulation.setCPUThrottlingRate", { rate: STRESS_CPU_RATE }).catch(() => undefined);
}

async function stressContext(context: BrowserContext): Promise<void> {
  context.on("page", (page) => void stressPage(page));
  await context.route(
    (url) => url.pathname.startsWith("/api/"),
    async (route) => {
      const late = Math.random() < 0.5;
      const wait = () => new Promise((done) => setTimeout(done, Math.random() * STRESS_DELAY_MS));
      try {
        if (!late) {
          await wait();
          await route.fallback();
          return;
        }
        const response = await route.fetch({ timeout: 0 });
        await wait();
        await route.fulfill({ response });
      } catch {
        // The page aborted the request or closed, or the daemon is down: fail it as the network would.
        await route.abort().catch(() => undefined);
      }
    },
  );
}

// Specs assert HTTP and socket statuses themselves.
const NETWORK = [/^Failed to load resource:/, /^WebSocket connection to .* failed/];

export const test = base.extend<{ pageErrors: PageErrors; strictReads: "report" | "fail" }, { specDaemon: undefined }>({
  // Each spec file is its own project and so its own worker (playwright.config.ts): one daemon per file.
  specDaemon: [
    // biome-ignore lint/correctness/noEmptyPattern: Playwright reads fixture dependencies from this pattern.
    async ({}, use) => {
      const cleanup = await startSpecDaemon();
      try {
        await use(undefined);
      } finally {
        await cleanup();
      }
    },
    { scope: "worker", auto: true, timeout: 180_000 },
  ],
  strictReads: ["fail", { option: true }],
  pageErrors: [
    async ({ context, browser, strictReads }, use, testInfo) => {
      const found: { kind: string; text: string }[] = [];
      const allowed = [...NETWORK];
      const watchPage = (page: Page) => {
        page.on("pageerror", (error) => found.push({ kind: "pageerror", text: error.stack ?? error.message }));
        page.on("console", (message) => {
          const text = message.text();
          if (message.type() === "error") found.push({ kind: "console.error", text });
          else if (text.includes("STRICT_READ_UNTRACKED")) {
            if (strictReads === "fail") found.push({ kind: `console.${message.type()}`, text });
            else testInfo.annotations.push({ type: "strict-read", description: text.split("\n")[0] });
          }
        });
      };
      const watchContext = (watched: BrowserContext) => {
        for (const page of watched.pages()) watchPage(page);
        watched.on("page", watchPage);
      };
      watchContext(context);
      if (STRESS) await stressContext(context);
      const newContext = browser.newContext;
      browser.newContext = async function (this: typeof browser, ...args: Parameters<typeof newContext>) {
        const created = await newContext.apply(this, args);
        watchContext(created);
        if (STRESS) await stressContext(created);
        return created;
      };
      try {
        await use({ allow: (pattern) => allowed.push(pattern) });
      } finally {
        browser.newContext = newContext;
        // CI uploads the output folder: what the daemon saw is often the only evidence left.
        if (testInfo.status !== testInfo.expectedStatus) {
          await writeFile(testInfo.outputPath("daemon.log"), daemonLog());
        }
      }
      const unexpected = found
        .filter(({ text }) => !allowed.some((pattern) => pattern.test(text)))
        .map(({ kind, text }) => `${kind}: ${text}`);
      expect(unexpected, "uncaught page errors and console errors").toEqual([]);
    },
    { auto: true },
  ],
});
