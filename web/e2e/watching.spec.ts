import { execFile } from "node:child_process";
import { appendFile, chmod, mkdir, rename, rm, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { promisify } from "node:util";
import { allFiles, codeColumn, openAllFiles, openCheckout } from "./codeScreen";
import { expect, type Page, runPaletteCommand, test } from "./fixtures";

// Two browsers on one daemon, one watching files and one polling them as before, must
// show the same Files tree, Git tree and reader after the same changes on disk.

const run = promisify(execFile);
const PREFERENCES = "slopworld.preferences.v1";

/** The checkouts with their changes ("Git") or their own files ("Files"), as rows of Code. */
const region = (page: Page, name: string) =>
  name === "Files" ? allFiles(page) : codeColumn(page).getByRole("tree", { name: "Checkouts" });

async function showTab(page: Page, name: "Files" | "Git") {
  if (name === "Files") await openAllFiles(page);
  else await openCheckout(page);
}

/** Requests that poll files; a fixed count while nothing changes means none were sent. */
function reads(page: Page): string[] {
  const seen: string[] = [];
  page.on("request", (request) => {
    const { pathname } = new URL(request.url());
    if (["/api/browse", "/api/files/stat", "/api/git"].includes(pathname)) seen.push(pathname);
  });
  return seen;
}

/** Until a page has sent no read for longer than any poll waits; a polling page never gets there. */
async function quiet(seen: string[]): Promise<void> {
  let count = -1;
  let since = Date.now();
  await expect
    .poll(
      () => {
        if (seen.length !== count) since = Date.now();
        count = seen.length;
        return Date.now() - since;
      },
      { message: "idle reads while watching", timeout: 60_000, intervals: [200] },
    )
    .toBeGreaterThan(6_500);
}

/** Rows as drawn: name, counts, marks and nesting. */
const rows = (page: Page, name: string) =>
  region(page, name)
    .locator("[role=treeitem]")
    .evaluateAll(
      // "Git" is the changes alone: which page has All files unfolded is its own business.
      (all, changes) =>
        all
          .filter((row) => !changes || !row.closest("[role=group]"))
          .map((row) =>
            [
              row.getAttribute("aria-level"),
              row.className.replace(/\b(cursor|selected|active|focused)\b/g, "").trim(),
              row.textContent,
            ]
              .join(" ")
              .replace(/\s+/g, " "),
          ),
      name === "Git",
    );

test("a watching browser and a polling one show the same files", async ({ page, browser }) => {
  test.setTimeout(300_000);
  page.setDefaultTimeout(15_000);
  const url = process.env.SLOPWORLD_E2E_URL!;
  const checkout = dirname(process.env.SLOPWORLD_E2E_EDIT_FILE!);
  const at = (path: string) => join(checkout, path);
  const git = (...args: string[]) =>
    run("git", ["-C", checkout, "-c", "user.name=E2E", "-c", "user.email=e2e@example.invalid", ...args]);
  await writeFile(at(".gitignore"), "*.log\nbuilt/\n");
  await git("add", "-A");
  await git("commit", "-qm", "base");

  const context = await browser.newContext();
  const polling = await context.newPage();
  polling.setDefaultTimeout(60_000);
  try {
    const pages = [page, polling];
    const [watchingReads, pollingReads] = [reads(page), reads(polling)];
    await Promise.all(pages.map((each) => each.goto(url)));
    for (const each of pages) await expect(each.locator(".status")).toHaveText("connected");
    // The flag, through Settings as a person would turn it off.
    await runPaletteCommand(polling, "Settings: General");
    await polling.getByRole("checkbox", { name: "Watch for changes" }).uncheck();
    await expect
      .poll(() =>
        polling.evaluate(
          (key: string) => JSON.parse(localStorage.getItem(key) ?? "{}").device?.watchFiles,
          PREFERENCES,
        ),
      )
      .toBe(false);

    for (const each of pages) {
      await showTab(each, "Files");
      const files = region(each, "Files");
      const folder = files.locator(".browse-row").filter({ hasText: /^docs/ }).first();
      if ((await folder.getAttribute("aria-expanded")) !== "true") await folder.click();
      await files.locator(".browse-row").filter({ hasText: "live.md" }).click();
      await expect(each.locator(".pane-host:not(.hidden) .reader-path")).toContainText("live.md");
    }

    /** Both show the same at once and again after the polling page has read the disk. */
    async function same(step: string, name: "Files" | "Git", expected?: RegExp) {
      const agree = (timeout: number) =>
        expect(async () => {
          const [watched = [], polled] = await Promise.all(pages.map((each) => rows(each, name)));
          expect(watched, step).toEqual(polled);
          if (expected) expect(watched.join("\n"), step).toMatch(expected);
        }).toPass({ timeout, intervals: [250] });
      // Git has one read per poll, so one begun from here on shows the change.
      const polled =
        name === "Git" &&
        polling
          .waitForRequest((request) => new URL(request.url()).pathname === "/api/git")
          .then((request) => request.response());
      await Promise.all([agree(60_000), polled]);
      await page.waitForTimeout(name === "Git" ? 500 : 3_000);
      await agree(20_000);
    }

    await quiet(watchingReads);
    watchingReads.length = pollingReads.length = 0;
    await expect.poll(() => pollingReads.length, { message: "idle reads while polling" }).toBeGreaterThan(4);
    expect(watchingReads, "idle reads while watching").toEqual([]);

    await writeFile(at("docs/added.md"), "# Added\n");
    await same("add a file", "Files", /added\.md/);
    await rename(at("docs/added.md"), at("docs/renamed.md"));
    await same("rename a file", "Files", /renamed\.md/);
    await mkdir(at("docs/folder"));
    await same("add an empty folder", "Files", /folder/);
    await writeFile(at("docs/folder/first"), "1\n");
    await same("fill an empty folder", "Files");
    await writeFile(at("docs/noise.log"), "1\n");
    await writeFile(at("seen.log"), "1\n");
    await same("add ignored files", "Files");
    await writeFile(at(".gitignore"), "built/\n");
    await same("stop ignoring them", "Files", /noise\.log/);
    await writeFile(at("docs/live.md"), "# Changed\n");
    for (const each of pages)
      await expect(
        each.locator(".pane-host:not(.hidden) .reader-body").getByRole("heading", { name: "Changed" }),
      ).toBeVisible();
    await rename(at("docs"), at("away"));
    await rename(at("away"), at("docs"));
    await same("move a folder away and back", "Files", /renamed\.md/);

    for (const each of pages) await showTab(each, "Git");
    await same("open Git", "Git", /renamed\.md/);
    await writeFile(at("editable.txt"), "original\nsecond line\nthird line\n");
    await same("edit a file", "Git", /editable\.txt.*\+?1/);
    await appendFile(at("editable.txt"), "fourth\n");
    await same("edit it again: only the counts differ", "Git", /editable\.txt.*\+?2/);
    await git("add", "editable.txt");
    await same("stage it", "Git", /Staged/);
    await mkdir(at("deep/er"), { recursive: true });
    await writeFile(at("deep/er/x"), "1\n");
    await same("add a nested folder", "Git", /deep/);
    await rm(at("deep"), { recursive: true });
    await same("remove it", "Git");
    await git("commit", "-qam", "change");
    await same("commit", "Git");
    await git("checkout", "-qb", "topic/one");
    await same("switch branch", "Git", /topic\/one/);
    await chmod(at("editable.txt"), 0o755);
    await same("change a mode", "Git", /editable\.txt/);
    await git("stash", "-qu");
    await same("stash", "Git");
    await git("stash", "pop", "-q");
    await same("unstash", "Git", /editable\.txt/);

    // A lost connection and a hidden page must not leave the watching page behind.
    await page.context().setOffline(true);
    await page.context().setOffline(false);
    await page.reload();
    await expect(page.locator(".status")).toHaveText("connected");
    await showTab(page, "Git");
    await writeFile(at("after-reload"), "1\n");
    await same("change after a reload", "Git", /after-reload/);

    // And the flag back on arms the other page too.
    await runPaletteCommand(polling, "Settings: General");
    await polling.getByRole("checkbox", { name: "Watch for changes" }).check();
    await quiet(pollingReads);
  } finally {
    await context.close();
  }
});
