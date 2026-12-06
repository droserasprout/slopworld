import { readFile, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { LibraryItemSchema, SessionsReplySchema } from "../src/protocol/gen/slopworld_pb";
import { cleaned, expect, type Page, test } from "./fixtures";

// File and Git operations run against the daemon, through their menus and notices.

const checkout = () => dirname(process.env.SLOPWORLD_E2E_EDIT_FILE!);
const notice = (page: Page, text: string) => page.locator(".notices .notice-text").filter({ hasText: text });

test.beforeEach(async ({ page }) => {
  await page.goto(process.env.SLOPWORLD_E2E_URL!);
  await expect(page.locator(".status")).toHaveText("connected");
});

async function menu(page: Page, target: ReturnType<Page["locator"]>, item: string) {
  await target.click({ button: "right" });
  await page.getByRole("menuitem", { name: item, exact: true }).click();
}

test("Files creates, renames and removes a file in a folder", async ({ page }) => {
  if ((await page.getByRole("region", { name: "Files" }).count()) === 0) await page.keyboard.press("F2");
  const files = page.getByRole("region", { name: "Files" });
  const root = files.locator(".browse-heading").filter({ hasText: "E2E-Checkout" });
  if ((await root.getAttribute("aria-expanded")) !== "true") await root.click();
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

test("Git stages, commits and discards through the daemon", async ({ page }) => {
  await writeFile(join(checkout(), "tracked.txt"), "first\n");
  await page.getByRole("navigation", { name: "Sidebar tabs" }).getByRole("button", { name: "Git" }).click();
  const git = page.getByRole("region", { name: "Git" });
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

test("Search opens a match in its own pager at the line and jumps within it", async ({ page }) => {
  await page.getByRole("navigation", { name: "Sidebar tabs" }).getByRole("button", { name: "Search" }).click();
  const search = page.getByRole("region", { name: "Search" });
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
      // Every search pager on the file: a second one is the regression this guards.
      return all
        .filter((entry) => entry.props.reader === "search" && entry.props.path === "docs/guide.md")
        .map((pane) => ({ id: pane.id, session: pane.props.session, line: pane.props.line }));
    });
  await search.locator(".search-match").filter({ hasText: "open task" }).click();
  await expect
    .poll(reader, { timeout: 15_000 })
    .toEqual([{ id: expect.any(String), session: expect.any(String), line: "4" }]);
  const [first] = await reader();

  // Record the keys the app sends, to see the reused pager jump.
  await page.evaluate(() => {
    type Payload = { case?: string; value?: { name?: string; keys?: string[] } };
    const hub = (window as unknown as { slopApp: { hub: { send(payload: Payload): boolean } } }).slopApp.hub;
    const sent: Payload[] = [];
    (window as unknown as { sentKeys: Payload[] }).sentKeys = sent;
    const send = hub.send.bind(hub);
    hub.send = (payload) => {
      if (payload.case === "keys") sent.push(payload);
      return send(payload);
    };
  });
  const jumps = () =>
    page.evaluate(() =>
      (window as unknown as { sentKeys: { value: { name: string; keys: string[] } }[] }).sentKeys.map(
        ({ value }) => `${value.name} ${value.keys.join(" ")}`,
      ),
    );

  // Another match in the same file reuses the search pager and moves it to that line.
  await query.fill("done task");
  await query.press("Enter");
  await search.locator(".search-match").filter({ hasText: "done task" }).click();
  await expect.poll(jumps, { timeout: 15_000 }).toEqual([`${first!.session} 3g`]);
  expect(await reader()).toEqual([first]);
});

const agents = (page: Page) => page.getByRole("tree", { name: "Agents" });

test("the ~ host shell is temporary: stopping it removes its row", async ({ page }) => {
  const before = await agents(page)
    .locator("[data-session]")
    .evaluateAll((rows) => rows.map((row) => row.getAttribute("data-session")));
  await page.getByRole("button", { name: "Add", exact: true }).click();
  await page.getByRole("menuitem", { name: /^Host shell/ }).click();
  await page.getByRole("menuitem", { name: /^~/ }).click();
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
  await expect(row).toHaveCount(0, { timeout: 15_000 });
});

test("Library Run starts a host session shown as a compact row under its project", async ({ page }) => {
  const created = await page.request.post(`${process.env.SLOPWORLD_E2E_URL!}/api/library`, {
    headers: { "content-type": "application/x-protobuf" },
    data: Buffer.from(
      toBinary(
        LibraryItemSchema,
        create(LibraryItemSchema, {
          name: "e2e-errand",
          kind: "shell",
          link: "project",
          project: "E2E-Checkout",
          host: true,
          agentTemplate: "",
          text: "echo errand-$((40 + 2)); sleep 60",
        }),
      ),
    ),
  });
  expect(created.ok(), await created.text()).toBe(true);
  try {
    await page.locator(".sidebar-tabs").getByRole("button", { name: "Library" }).click();
    const entries = page.getByRole("tree", { name: "Library entries" });
    await entries.getByRole("treeitem", { name: "e2e-errand", exact: true }).click({ button: "right" });
    await page.getByRole("menuitem", { name: "Run", exact: true }).click();
    // The run sits under its project as a compact host row (host and
    // temporary sessions look alike), and its terminal opens.
    const errand = agents(page).getByRole("treeitem", { name: /^e2e-errand/ });
    await expect(errand).toHaveClass(/role-(shell|errand)/, { timeout: 15_000 });
    await expect(errand).toHaveAttribute("aria-level", "2");
    await expect(page.getByRole("textbox", { name: "Terminal input for e2e-errand" })).toBeFocused();
  } finally {
    await removeLibraryRun(page, "e2e-errand");
  }
});

test("Library Run of an Ask item can start the errand in a temporary project", async ({ page }) => {
  const created = await page.request.post(`${process.env.SLOPWORLD_E2E_URL!}/api/library`, {
    headers: { "content-type": "application/x-protobuf" },
    data: Buffer.from(
      toBinary(
        LibraryItemSchema,
        create(LibraryItemSchema, {
          name: "e2e-scratch",
          kind: "shell",
          link: "ask",
          host: true,
          agentTemplate: "",
          text: "echo scratch-$((40 + 2)); pwd; sleep 60",
        }),
      ),
    ),
  });
  expect(created.ok(), await created.text()).toBe(true);
  try {
    await page.locator(".sidebar-tabs").getByRole("button", { name: "Library" }).click();
    const entries = page.getByRole("tree", { name: "Library entries" });
    await entries.getByRole("treeitem", { name: "e2e-scratch", exact: true }).click({ button: "right" });
    await page.getByRole("menuitem", { name: "Run", exact: true }).click();
    // Ask lists every project, then the temporary one (`LibraryActions.WhereOptions`).
    const where = page.getByRole("menuitem");
    await expect(where.first()).toHaveText(/^E2E-Checkout {2}- {2}\//);
    const scratch = where.filter({ hasText: /^A temporary project under \// });
    const root = (await scratch.textContent())!.replace(/^A temporary project under /, "");
    await scratch.click();

    await expect(page.getByRole("textbox", { name: /^Terminal input for e2e-scratch/ })).toBeFocused({
      timeout: 15_000,
    });
    const sessions = fromBinary(
      SessionsReplySchema,
      await (await page.request.get(`${process.env.SLOPWORLD_E2E_URL!}/api/sessions`)).body(),
    ).sessions;
    const errand = sessions.find(({ name }) => name.startsWith("e2e-scratch"))!;
    // A new scratch directory under the daemon's temporary root, not the checkout.
    expect(errand.ephemeral).toBe(true);
    expect(errand.dir.startsWith(root.replace(/\/$/, "") + "/")).toBe(true);
    expect(errand.project).not.toBe("E2E-Checkout");
    // Temporary projects sit with loose sessions in the tree.
    await expect(agents(page).locator(`[data-session="${errand.name}"]`)).toHaveAttribute("aria-level", "1");
  } finally {
    await removeLibraryRun(page, "e2e-scratch");
  }
});

/** Remove a library item and every session its runs started. */
async function removeLibraryRun(page: Page, item: string) {
  const base = process.env.SLOPWORLD_E2E_URL!;
  const listed = await page.request.get(`${base}/api/sessions`);
  await cleaned(listed);
  const runs = fromBinary(SessionsReplySchema, await listed.body()).sessions.filter(({ name }) =>
    name.startsWith(item),
  );
  for (const { name } of runs) {
    // A temporary run is gone once stopped (404); a run that already exited answers 409.
    const headers = { "content-type": "application/x-protobuf" };
    await cleaned(await page.request.post(`${base}/api/sessions/${name}/stop`, { headers }), 409);
    await cleaned(await page.request.delete(`${base}/api/sessions/${name}`));
  }
  await cleaned(await page.request.delete(`${base}/api/library/${item}`));
}
