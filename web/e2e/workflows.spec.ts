import { readFile, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { expect, test, type Page } from "@playwright/test";

// File and Git operations run against the daemon, with the mod's menus
// (`FilesActions.Menu`, `GitView.HeadMenu` / `RowMenu`) and notices.

const checkout = () => dirname(process.env.SLOPWORLD_E2E_EDIT_FILE!);
const notice = (page: Page, text: string) => page.locator(".notices .notice-text").filter({ hasText: text });

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => console.error(error));
  await page.goto(process.env.SLOPWORLD_E2E_URL!);
  await expect(page.locator(".status")).toHaveText("connected");
});

async function menu(page: Page, target: ReturnType<Page["locator"]>, item: string) {
  await target.click({ button: "right" });
  await page.getByRole("menuitem", { name: item, exact: true }).click();
}

test("Files creates, renames and removes a file in a folder", async ({ page }) => {
  if (await page.getByRole("region", { name: "Files" }).count() === 0) await page.keyboard.press("F2");
  const files = page.getByRole("region", { name: "Files" });
  const root = files.locator(".browse-heading").filter({ hasText: "E2E-Checkout" });
  if (await root.getAttribute("aria-expanded") !== "true") await root.click();
  const docs = files.locator(".browse-row").filter({ hasText: /^docs$/ });

  await menu(page, docs, "New file");
  const create = page.getByRole("dialog", { name: "New file" });
  await expect(create.getByRole("textbox")).toHaveValue("untitled");
  await create.getByRole("textbox").fill("made.txt");
  await create.getByRole("textbox").press("Enter");
  if (await docs.getAttribute("aria-expanded") !== "true") await docs.click();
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
  await expect(page.getByRole("menuitem")).toHaveText(
    ["Refresh", "Copy repository path", "Stage all", "Unstage all", "Commit staged changes", "Diff all", "Terminal (host)"]);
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
  const reader = () => page.evaluate(() => {
    type Pane = { id: string; view: string; props: Record<string, string> };
    type Node = { panes?: Pane[]; children?: Node[] };
    const app = (window as unknown as { slopApp: { workspace: { layout: { get(): Node | null } } } }).slopApp;
    const all: Pane[] = [];
    const walk = (node: Node | null) => { if (!node) return; all.push(...node.panes ?? []); node.children?.forEach(walk); };
    walk(app.workspace.layout.get());
    const pane = all.find((entry) => entry.props.reader === "search" && entry.props.path === "docs/guide.md");
    return pane ? { id: pane.id, session: pane.props.session, line: pane.props.line } : null;
  });
  await search.locator(".search-match").filter({ hasText: "open task" }).click();
  await expect.poll(reader, { timeout: 15_000 }).toMatchObject({ line: "4" });
  const first = (await reader())!;

  // Another match in the same file reuses the search pager rather than opening another.
  await query.fill("done task");
  await query.press("Enter");
  await search.locator(".search-match").filter({ hasText: "done task" }).click();
  await page.waitForTimeout(500);
  expect(await reader()).toMatchObject({ id: first.id, session: first.session });
});
