import { expect, test, type Page } from "@playwright/test";

// Wave 3: the sidebar node tree, the F9 open-files pane, keys and the stopped grid.

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => console.error(error));
  await page.goto(process.env.SLOPWORLD_E2E_URL!);
  await expect(page.locator(".status")).toHaveText("connected");
});

const tree = (page: Page) => page.getByRole("tree", { name: "Agents" });
const row = (page: Page, label: string) =>
  tree(page).locator("[data-session]").filter({ has: page.getByText(label, { exact: true }) });

async function confirm(page: Page, action: string) {
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: action, exact: true }).click();
  await expect(dialog).toBeHidden();
}

test("the Agents tree lists loose shells first and folds projects", async ({ page }) => {
  const items = tree(page).getByRole("treeitem");
  await expect(row(page, "E2E-Shell")).toBeVisible();
  const head = items.filter({ hasText: "E2E-Checkout" });
  await expect(head).toHaveAttribute("aria-expanded", "true");
  await expect(head).toContainText("0/0");

  // Sessions without a project come before every project header.
  const labels = await items.evaluateAll((nodes) => nodes.map((node) => node.getAttribute("aria-expanded") === null ? "row" : "head"));
  const firstHead = labels.indexOf("head");
  expect(firstHead).toBeGreaterThan(0);
  expect(labels.slice(0, firstHead).every((kind) => kind === "row")).toBe(true);

  await head.click();
  await expect(head).toHaveAttribute("aria-expanded", "false");
  // Device preferences save after a short debounce; let the fold reach the daemon.
  await page.waitForTimeout(1_000);
  await page.reload();
  await expect(tree(page).getByRole("treeitem").filter({ hasText: "E2E-Checkout" })).toHaveAttribute("aria-expanded", "false");
  await tree(page).getByRole("treeitem").filter({ hasText: "E2E-Checkout" }).click();
  await expect(tree(page).getByRole("treeitem").filter({ hasText: "E2E-Checkout" })).toHaveAttribute("aria-expanded", "true");
});

test("sidebar keys act on the cursor row and Alt+1 selects by position", async ({ page }) => {
  await tree(page).focus();
  await page.keyboard.press("Home");
  // Walk to the fixture shell, then open its label dialog with L.
  for (let i = 0; i < 10; i++) {
    const cursor = tree(page).locator(".cursor");
    if (await cursor.filter({ has: page.getByText("E2E-Shell", { exact: true }) }).count()) break;
    await page.keyboard.press("ArrowDown");
  }
  await page.keyboard.press("l");
  const dialog = page.getByRole("dialog", { name: "Change session label" });
  await expect(dialog).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();

  await page.keyboard.press("Alt+1");
  const first = await tree(page).locator("[data-session]").first().getAttribute("data-session");
  await expect(page.getByRole("textbox", { name: `Terminal input for ${first}` })).toBeFocused();
  await expect(page.locator(".topbar-context")).toContainText(first!);

  // F12 leaves the focused terminal and brings the last one back.
  await page.keyboard.press("F12");
  await expect(page.locator(".pane-host:not(.hidden) .terminal-view")).toHaveCount(0);
  await page.keyboard.press("F12");
  await expect(page.locator(".pane-host:not(.hidden) .terminal-view")).toHaveCount(1);
});

test("the tree is always on; panes are tree rows; tab buttons sit in a row below", async ({ page }) => {
  // The tree stays while the lower tab pane toggles with F2.
  const tabs = page.getByRole("navigation", { name: "Sidebar tabs" });
  const buttons = tabs.getByRole("button");
  const [one, two] = [await buttons.nth(0).boundingBox(), await buttons.nth(1).boundingBox()];
  expect(Math.abs(one!.y - two!.y)).toBeLessThan(2);
  expect(two!.x).toBeGreaterThan(one!.x);
  if (await page.getByRole("region", { name: "Files" }).count() === 0) await page.keyboard.press("F2");
  await expect(page.getByRole("region", { name: "Files" })).toBeVisible();
  await page.keyboard.press("F2");
  await expect(page.getByRole("region", { name: "Files" })).toHaveCount(0);
  await expect(tree(page)).toBeVisible();
  await page.keyboard.press("F2");

  // Opening a file adds a preview row to the Open section, not a tab strip.
  const root = page.locator("aside .files-node").filter({ hasText: "E2E-Checkout" });
  if (await root.getAttribute("aria-expanded") !== "true") await root.click();
  await page.locator("aside .files-node").filter({ hasText: "editable.txt" }).click();
  const open = tree(page).locator(".tree-section");
  await expect(open).toHaveAttribute("aria-expanded", "true");
  const entry = tree(page).locator("[data-pane]").filter({ hasText: "editable.txt" });
  await expect(entry).toHaveClass(/\bpreview\b/);
  // No tab strip or pane header: the top bar names the focused pane.
  await expect(page.locator(".group-header, .tabs, [role=tab]")).toHaveCount(0);
  await expect(page.locator(".topbar-context")).toContainText("editable.txt");

  await entry.dblclick();
  await expect(entry).not.toHaveClass(/\bpreview\b/);

  // F9 folds the Open section without closing anything.
  await page.locator(".brand").click();
  await page.keyboard.press("F9");
  await expect(open).toHaveAttribute("aria-expanded", "false");
  await expect(entry).toHaveCount(0);
  await expect(page.locator(".pane-host:not(.hidden) .reader-path")).toContainText("editable.txt");
  await page.keyboard.press("F9");
  await expect(entry).toBeVisible();

  await entry.click({ button: "middle" });
  await expect(page.locator(".topbar-context")).not.toContainText("editable.txt");
  await expect(open).toHaveCount(0);

  // F1 focuses the tree.
  await page.locator(".brand").click();
  await page.keyboard.press("F1");
  await expect(tree(page)).toBeFocused();
});

test("? opens shortcut help outside a terminal", async ({ page }) => {
  await page.locator(".brand").click();
  await page.keyboard.press("Shift+Slash");
  await expect(page.getByRole("heading", { name: "Keyboard shortcuts" })).toBeVisible();
  await expect(page.getByRole("region", { name: "Sidebar (tree focused)" })).toContainText("Duplicate agent");
  await page.locator(".brand").click();
  await page.keyboard.press("Shift+Slash");
  await expect(page.getByRole("heading", { name: "Keyboard shortcuts" })).toHaveCount(0);
});

test("the + menu opens a project shell, and a stopped shell shows its action grid", async ({ page }) => {
  await page.getByRole("button", { name: "Add", exact: true }).click();
  await page.getByRole("menuitem", { name: /^Host shell/ }).click();
  await page.getByRole("menuitem", { name: /^E2E-Checkout/ }).click();
  const head = tree(page).getByRole("treeitem").filter({ hasText: "E2E-Checkout" });
  await expect(head).toHaveAttribute("aria-expanded", "true");
  const shell = tree(page).locator(".role-shell[data-session]").filter({ hasNot: page.getByText("E2E-Shell", { exact: true }) })
    .filter({ hasNot: page.getByText("E2E-Other-Shell", { exact: true }) });
  await expect(shell).toHaveCount(1);
  const name = (await shell.getAttribute("data-session"))!;
  await expect(page.getByRole("textbox", { name: `Terminal input for ${name}` })).toBeFocused();

  await shell.click({ button: "right" });
  await page.getByRole("menuitem", { name: /^Stop/ }).click();
  await confirm(page, "Stop");
  const grid = page.getByRole("group", { name: `${name} is stopped` });
  await expect(grid).toBeVisible();
  await expect(grid.getByRole("button", { name: /^Start/ })).toBeEnabled();

  await grid.getByRole("button", { name: /^Remove shell/ }).click();
  await confirm(page, "Remove shell");
  await expect(tree(page).locator(`[data-session="${name}"]`)).toHaveCount(0);
});
