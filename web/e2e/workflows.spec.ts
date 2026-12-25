import { execFile } from "node:child_process";
import { mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { promisify } from "node:util";
import { fromBinary } from "@bufbuild/protobuf";
import { LibraryItemSchema, SessionsReplySchema } from "../src/protocol/gen/slopworld_pb";
import { codeColumn, openAllFiles, openCheckout } from "./codeScreen";
import { cleaned, expect, openClient, openHostShell, type Page, PROTOBUF, protobuf, test } from "./fixtures";

// File and Git operations run against the daemon, through their menus and notices.

const checkout = () => dirname(process.env.SLOPWORLD_E2E_EDIT_FILE!);
const notice = (page: Page, text: string) => page.locator(".notices .notice-text").filter({ hasText: text });

test.beforeEach(async ({ page }) => {
  await openClient(page);
});

async function menu(page: Page, target: ReturnType<Page["locator"]>, item: string) {
  await target.click({ button: "right" });
  await page.getByRole("menuitem", { name: item, exact: true }).click();
}

test("Code creates, renames and removes a file in a folder", async ({ page }) => {
  const files = await openAllFiles(page);
  const docs = files.locator(".browse-row").filter({ hasText: /^docs$/ });

  await menu(page, docs, "New file");
  const create = page.getByRole("dialog", { name: "New file" });
  await expect(create.getByRole("textbox")).toHaveValue("untitled");
  await create.getByRole("textbox").fill("made.txt");
  await create.getByRole("textbox").press("Enter");
  if ((await docs.getAttribute("aria-expanded")) !== "true") await docs.click();
  const made = files.locator(".browse-row").filter({ hasText: /^made\.txt$/ });
  await expect(made).toBeVisible();
  expect(await readFile(join(checkout(), "docs", "made.txt"), "utf8")).toBe("");

  await menu(page, made, "Rename");
  const rename = page.getByRole("dialog", { name: "Rename made.txt" });
  await rename.getByRole("textbox").fill("renamed.txt");
  await rename.getByRole("textbox").press("Enter");
  const renamed = files.locator(".browse-row").filter({ hasText: /^renamed\.txt$/ });
  await expect(renamed).toBeVisible();
  await expect(made).toHaveCount(0);

  await menu(page, renamed, "Remove");
  const confirm = page.getByRole("dialog").filter({ hasText: "Remove file 'renamed.txt'?" });
  await confirm.getByRole("button", { name: "Confirm" }).click();
  await expect(renamed).toHaveCount(0);
});

test("Code stages, commits and discards through the daemon", async ({ page }) => {
  await writeFile(join(checkout(), "tracked.txt"), "first\n");
  const git = await openCheckout(page);
  const head = git.locator(".browse-heading").filter({ hasText: "E2E-Checkout" });
  const row = git.locator(".browse-row").filter({ hasText: "tracked.txt" });
  const staged = git.getByRole("treeitem").filter({ hasText: /^Staged/ });
  await menu(page, head, "Refresh");
  await expect(row).toBeVisible();

  await menu(page, row, "Stage");
  await expect(notice(page, "staged tracked.txt")).toBeVisible();
  await expect(staged).toBeVisible();

  // Only the staged file is committed; untracked fixtures stay under Unstaged.
  await head.click({ button: "right" });
  await expect(page.getByRole("menuitem")).toHaveText([
    "Refresh",
    "Copy repository path",
    "Stage all",
    "Unstage all",
    "Commit staged changes",
    "Diff all",
    "Terminal (host)",
  ]);
  await page.getByRole("menuitem", { name: "Commit staged changes" }).click();
  const commit = page.getByRole("dialog", { name: "Commit 'E2E-Checkout'" });
  await expect(commit).toContainText("Only staged changes will be committed.");
  await commit.getByRole("textbox").fill("Add tracked.txt");
  await commit.getByRole("button", { name: "Commit" }).click();
  await expect(notice(page, "committed changes")).toBeVisible();
  await expect(staged).toHaveCount(0);
  await expect(row).toHaveCount(0);

  // A modified tracked file is discarded back to the committed text.
  await writeFile(join(checkout(), "tracked.txt"), "changed\n");
  await menu(page, head, "Refresh");
  await expect(row).toBeVisible();
  await menu(page, row, "Discard");
  const confirm = page.getByRole("dialog").filter({ hasText: "Restore the indexed version of tracked.txt" });
  await confirm.getByRole("button", { name: "Confirm" }).click();
  await expect(notice(page, "discarded tracked.txt")).toBeVisible();
  await expect(row).toHaveCount(0);
  expect(await readFile(join(checkout(), "tracked.txt"), "utf8")).toBe("first\n");
});

test("Search opens a match in its own code pane at the line and jumps within it", async ({ page }) => {
  await page.keyboard.press("F4");
  const search = codeColumn(page);
  const query = search.getByRole("searchbox", { name: "Search files" });
  await query.fill("open task");
  await query.press("Enter");
  const reader = () =>
    page.evaluate(() => {
      type Pane = { id: string; view: string; props: Record<string, string> };
      type Node = { panes?: Pane[]; children?: Node[] };
      const app = (window as unknown as { slopApp: { workspace: { layout: { get(): Node | null } } } }).slopApp;
      const all: Pane[] = [];
      const walk = (node: Node | null) => {
        if (!node) return;
        all.push(...(node.panes ?? []));
        node.children?.forEach(walk);
      };
      walk(app.workspace.layout.get());
      return all
        .filter(
          (entry) => entry.view === "code" && entry.props.source === "search" && entry.props.path === "docs/guide.md",
        )
        .map((pane) => ({ id: pane.id, line: pane.props.line }));
    });
  const current = page.locator(".pane-host:not(.hidden) .cm-activeLine");
  await search.locator(".search-match").filter({ hasText: "open task" }).click();
  await expect.poll(reader, { timeout: 60_000 }).toEqual([{ id: expect.any(String), line: "4" }]);
  await expect(current).toContainText("open task");
  const [first] = await reader();

  await query.fill("done task");
  await query.press("Enter");
  await search.locator(".search-match").filter({ hasText: "done task" }).click();
  await expect.poll(reader).toEqual([{ id: first!.id, line: "3" }]);
  await expect(current).toContainText("done task");
});

test("a changed file keeps the other rows and the keyboard's place in the change tree", async ({ page }) => {
  const folder = join(checkout(), "row-probe");
  await mkdir(folder);
  try {
    await writeFile(join(folder, "one.txt"), "one\n");
    const panel = await openCheckout(page);
    const head = panel.locator(".browse-heading").filter({ hasText: "E2E-Checkout" });
    const row = (text: string | RegExp) => panel.locator(".browse-row").filter({ hasText: text });
    await menu(page, head, "Refresh");
    // The menu offers Stage all once the file has been read.
    await expect(row(/one\.txt\s*\?/)).toBeVisible();
    await menu(page, head, "Stage all");
    // Staging moves a file to a row of its own under Staged: take the row marked A there,
    // not the untracked one a slow staging still shows.
    const one = row(/one\.txt\s*A\s*\+1/);
    await expect(one).toBeVisible();
    await one.focus();
    const before = await one.elementHandle();

    await writeFile(join(folder, "two.txt"), "two\n");
    await menu(page, head, "Stage all");
    await expect(row(/two\.txt\s*A\s*\+1/)).toBeVisible();
    expect(await before!.evaluate((element) => element.isConnected)).toBe(true);

    // An agent's edit reaches the tree on its own, with the focus still on the row.
    await one.focus();
    await writeFile(join(folder, "three.txt"), "three\n");
    await expect(row("three.txt").first()).toBeVisible({ timeout: 60_000 });
    await expect(one).toBeFocused();
    expect(await before!.evaluate((element) => element === document.activeElement)).toBe(true);
  } finally {
    await rm(folder, { recursive: true, force: true });
    await promisify(execFile)("git", ["reset", "--quiet"], { cwd: checkout() });
  }
});

test("Search lists a checkout's first 100 matches and the rest on request", async ({ page }) => {
  const names = ["many-a.txt", "many-b.txt"].map((name) => join(checkout(), name));
  try {
    for (const name of names) await writeFile(name, "manyprobe line\n".repeat(80));
    await page.keyboard.press("F4");
    const code = codeColumn(page);
    const query = code.getByRole("searchbox", { name: "Search files" });
    await query.fill("manyprobe");
    await query.press("Enter");
    const matches = code.locator(".search-match");
    await expect(matches).toHaveCount(100);
    // A file's heading counts all its matches, listed or not.
    await expect(code.locator(".browse-row.directory").filter({ hasText: "many-b.txt" })).toContainText("80");
    const more = code.getByRole("treeitem", { name: "Show 60 more matches" });
    await more.focus();
    await page.keyboard.press("Enter");
    await expect(matches).toHaveCount(160);
    await expect(more).toHaveCount(0);
    // The keyboard goes on from the first match the row stood for.
    await expect(matches.nth(100)).toBeFocused();
  } finally {
    for (const name of names) await rm(name, { force: true });
  }
});

const agents = (page: Page) => page.getByRole("tree", { name: "Agents" });

test("the ~ host shell is temporary: stopping it removes its row", async ({ page }) => {
  // The session list lands after "connected": wait for a fixture row before counting rows.
  await expect(agents(page).locator(`[data-session="${process.env.SLOPWORLD_E2E_SESSION}"]`)).toBeVisible();
  const before = await agents(page)
    .locator("[data-session]")
    .evaluateAll((rows) => rows.map((row) => row.getAttribute("data-session")));
  await openHostShell(page, "~");
  const shell = agents(page).locator("[data-session]").filter({ hasNotText: /^$/ });
  await expect
    .poll(async () => (await shell.evaluateAll((rows) => rows.map((row) => row.getAttribute("data-session")))).length)
    .toBe(before.length + 1);
  const name = (await shell.evaluateAll((rows) => rows.map((row) => row.getAttribute("data-session")))).find(
    (each) => !before.includes(each),
  )!;
  const row = agents(page).locator(`[data-session="${name}"]`);
  await expect(row).toHaveClass(/role-shell/);
  // A shell stops without a confirm; the ~ shell is temporary, so its row goes with it.
  await row.click({ button: "right" });
  await page.getByRole("menuitem", { name: /^Stop/ }).click();
  await expect(row).toHaveCount(0, { timeout: 60_000 });
});

test("Library Run starts a host session shown as a compact row under its project", async ({ page }) => {
  const created = await page.request.post(
    `${process.env.SLOPWORLD_E2E_URL!}/api/library`,
    protobuf(LibraryItemSchema, {
      name: "e2e-errand",
      kind: "shell",
      link: "project",
      project: "E2E-Checkout",
      host: true,
      agentTemplate: "",
      text: "echo errand-$((40 + 2)); sleep 60",
    }),
  );
  expect(created.ok(), await created.text()).toBe(true);
  try {
    await page
      .getByRole("navigation", { name: "Screens" })
      .getByRole("button", { name: /^Library/ })
      .click();
    const entries = page.getByRole("tree", { name: "Library entries" });
    await entries.getByRole("treeitem", { name: "e2e-errand", exact: true }).click({ button: "right" });
    await page.getByRole("menuitem", { name: "Run", exact: true }).click();
    const errand = agents(page).getByRole("treeitem", { name: /^e2e-errand/ });
    await expect(errand).toHaveClass(/role-(shell|errand)/, { timeout: 60_000 });
    await expect(errand).toHaveAttribute("aria-level", "2");
    await expect(page.getByRole("textbox", { name: "Terminal input for e2e-errand" })).toBeFocused();
  } finally {
    await removeLibraryRun(page, "e2e-errand");
  }
});

test("Library Run of an Ask item can start the errand in a temporary project", async ({ page }) => {
  const created = await page.request.post(
    `${process.env.SLOPWORLD_E2E_URL!}/api/library`,
    protobuf(LibraryItemSchema, {
      name: "e2e-scratch",
      kind: "shell",
      link: "ask",
      host: true,
      agentTemplate: "",
      text: "echo scratch-$((40 + 2)); pwd; sleep 60",
    }),
  );
  expect(created.ok(), await created.text()).toBe(true);
  try {
    await page
      .getByRole("navigation", { name: "Screens" })
      .getByRole("button", { name: /^Library/ })
      .click();
    const entries = page.getByRole("tree", { name: "Library entries" });
    // The menu names the temporary folder as the page knew it when the menu opened.
    await page.waitForFunction(() =>
      (
        window as unknown as { slopApp: { services: { library: { temporaryRoot: { value: { get(): unknown } } } } } }
      ).slopApp.services.library.temporaryRoot.value.get(),
    );
    await entries.getByRole("treeitem", { name: "e2e-scratch", exact: true }).click({ button: "right" });
    await page.getByRole("menuitem", { name: "Run", exact: true }).click();
    const where = page.getByRole("menuitem");
    await expect(where.first()).toHaveText(/^E2E-Checkout {2}- {2}\//);
    const scratch = where.filter({ hasText: /^A temporary project under \// });
    const root = (await scratch.textContent())!.replace(/^A temporary project under /, "");
    await scratch.click();

    await expect(page.getByRole("textbox", { name: /^Terminal input for e2e-scratch/ })).toBeFocused({
      timeout: 60_000,
    });
    const sessions = fromBinary(
      SessionsReplySchema,
      await (await page.request.get(`${process.env.SLOPWORLD_E2E_URL!}/api/sessions`)).body(),
    ).sessions;
    const errand = sessions.find(({ name }) => name.startsWith("e2e-scratch"))!;
    expect(errand.ephemeral).toBe(true);
    expect(errand.dir.startsWith(root.replace(/\/$/, "") + "/")).toBe(true);
    expect(errand.project).not.toBe("E2E-Checkout");
    await expect(agents(page).locator(`[data-session="${errand.name}"]`)).toHaveAttribute("aria-level", "1");
  } finally {
    await removeLibraryRun(page, "e2e-scratch");
  }
});

async function removeLibraryRun(page: Page, item: string) {
  const base = process.env.SLOPWORLD_E2E_URL!;
  const listed = await page.request.get(`${base}/api/sessions`);
  await cleaned(listed);
  const runs = fromBinary(SessionsReplySchema, await listed.body()).sessions.filter(({ name }) =>
    name.startsWith(item),
  );
  for (const { name } of runs) {
    // A temporary run is gone once stopped (404); a run that already exited answers 409.
    const headers = PROTOBUF;
    await cleaned(await page.request.post(`${base}/api/sessions/${name}/stop`, { headers }), 409);
    await cleaned(await page.request.delete(`${base}/api/sessions/${name}`));
  }
  await cleaned(await page.request.delete(`${base}/api/library/${item}`));
}
