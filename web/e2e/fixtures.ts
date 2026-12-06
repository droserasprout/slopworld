// The Playwright `test` every spec imports: it fails a test whose pages throw.
//
// A view can throw on a stale reply while the UI still shows the expected text, so an
// uncaught page error or a console error fails the test in teardown. So does a Solid
// STRICT_READ_UNTRACKED warning: a read that will not update. A spec can lower that to
// `strict-read` report annotations with `test.use({ strictReads: "report" })` while it
// is being fixed. This covers every page of the test's context and of any context the
// test opens with `browser.newContext()`.

import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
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

export type { APIRequestContext, Locator, Page } from "@playwright/test";
export { expect };

/**
 * Check a cleanup request: it must succeed, or find the thing already gone. A cleanup
 * that silently fails leaks state that breaks a later spec far from the cause.
 */
export async function cleaned(response: APIResponse, ...tolerated: number[]): Promise<void> {
  const status = response.status();
  const body = await response.text();
  // The daemon answers a session it does not know with 400 "no such session".
  const gone = status === 404 || (status === 400 && body.includes("no such session"));
  expect(response.ok() || gone || tolerated.includes(status), `${response.url()}: HTTP ${status} ${body}`).toBe(true);
}

/** Delete an agent template at its listed version, as the daemon requires; a missing one is fine. */
export async function removeTemplate(request: APIRequestContext, name: string): Promise<void> {
  const base = process.env.SLOPWORLD_E2E_URL!;
  const listed = await request.get(`${base}/api/templates`);
  await cleaned(listed);
  const template = fromBinary(TemplatesReplySchema, await listed.body()).templates.find((each) => each.name === name);
  if (!template) return;
  const path = `${base}/api/templates/${encodeURIComponent(name)}?version=${template.version}`;
  await cleaned(await request.delete(path, { headers: { "content-type": "application/x-protobuf" } }));
}

/**
 * Stop and delete a session. A running agent must stop before it can be deleted; one
 * that is not running, or already gone, is fine.
 */
export async function removeSession(request: APIRequestContext, name: string): Promise<void> {
  const base = process.env.SLOPWORLD_E2E_URL!;
  const headers = { "content-type": "application/x-protobuf" };
  await cleaned(await request.post(`${base}/api/sessions/${name}/stop`, { headers }), 409);
  await cleaned(await request.delete(`${base}/api/sessions/${name}`, { headers }));
}

export interface PageErrors {
  /** Tolerate diagnostics matching `pattern` for the rest of this test. */
  allow(pattern: RegExp): void;
}

/**
 * Snapshot the daemon's shared preferences (theme, color mode...) that every device and
 * every later spec sees. `page` must have loaded the app. Call the returned function in
 * `finally` to put them back.
 */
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
        const response = await page.request.put(path, {
          headers: { "content-type": "application/x-protobuf" },
          data: Buffer.from(toBinary(ClientPreferencesUpdateSchema, update)),
        });
        return response.status();
      })
      .toBe(200);
  };
}

/**
 * The browser's own reports of HTTP and socket outcomes. Specs that care assert the
 * status themselves, and several deliberately provoke conflicts or a daemon restart.
 */
const NETWORK = [/^Failed to load resource:/, /^WebSocket connection to .* failed/];

export const test = base.extend<{ pageErrors: PageErrors; strictReads: "report" | "fail" }>({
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
      const newContext = browser.newContext;
      browser.newContext = async function (this: typeof browser, ...args: Parameters<typeof newContext>) {
        const created = await newContext.apply(this, args);
        watchContext(created);
        return created;
      };
      try {
        await use({ allow: (pattern) => allowed.push(pattern) });
      } finally {
        browser.newContext = newContext;
      }
      const unexpected = found
        .filter(({ text }) => !allowed.some((pattern) => pattern.test(text)))
        .map(({ kind, text }) => `${kind}: ${text}`);
      expect(unexpected, "uncaught page errors and console errors").toEqual([]);
    },
    { auto: true },
  ],
});
