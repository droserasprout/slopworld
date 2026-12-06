import { mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, type Page, test } from "./fixtures";

// Wave 3: the sidebar node tree, the F9 open-files pane, keys and the stopped grid.

test.beforeEach(async ({ page }) => {
  await page.goto(process.env.SLOPWORLD_E2E_URL!);
  await expect(page.locator(".status")).toHaveText("connected");
});

const tree = (page: Page) => page.getByRole("tree", { name: "Agents" });
const row = (page: Page, label: string) =>
  tree(page)
    .locator("[data-session]")
    .filter({ has: page.getByText(label, { exact: true }) });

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
  const labels = await items.evaluateAll((nodes) =>
    nodes.map((node) => (node.getAttribute("aria-expanded") === null ? "row" : "head")),
  );
  const firstHead = labels.indexOf("head");
  expect(firstHead).toBeGreaterThan(0);
  expect(labels.slice(0, firstHead).every((kind) => kind === "row")).toBe(true);

  await head.click();
  await expect(head).toHaveAttribute("aria-expanded", "false");
  // Device preferences save after a short debounce; let the fold reach the daemon.
  await page.waitForTimeout(1_000);
  await page.reload();
  await expect(tree(page).getByRole("treeitem").filter({ hasText: "E2E-Checkout" })).toHaveAttribute(
    "aria-expanded",
    "false",
  );
  await tree(page).getByRole("treeitem").filter({ hasText: "E2E-Checkout" }).click();
  await expect(tree(page).getByRole("treeitem").filter({ hasText: "E2E-Checkout" })).toHaveAttribute(
    "aria-expanded",
    "true",
  );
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
  if ((await page.getByRole("region", { name: "Files" }).count()) === 0) await page.keyboard.press("F2");
  await expect(page.getByRole("region", { name: "Files" })).toBeVisible();
  await page.keyboard.press("F2");
  await expect(page.getByRole("region", { name: "Files" })).toHaveCount(0);
  await expect(tree(page)).toBeVisible();
  await page.keyboard.press("F2");

  // Opening a file adds a preview row to the Open section, not a tab strip.
  const root = page.locator("aside .browse-heading").filter({ hasText: "E2E-Checkout" });
  if ((await root.getAttribute("aria-expanded")) !== "true") await root.click();
  await page.locator("aside .browse-row").filter({ hasText: "notes.md" }).click();
  const open = tree(page).locator(".tree-section");
  await expect(open).toHaveAttribute("aria-expanded", "true");
  const entry = tree(page).locator("[data-pane]").filter({ hasText: "notes.md" });
  await expect(entry).toHaveClass(/\bpreview\b/);
  // No tab strip or pane header: the top bar names the focused pane.
  await expect(page.locator(".group-header, .tabs, [role=tab]")).toHaveCount(0);
  await expect(page.locator(".topbar-context")).toContainText("notes.md");

  await entry.dblclick();
  await expect(entry).not.toHaveClass(/\bpreview\b/);

  // F9 folds the Open section without closing anything.
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.keyboard.press("F9");
  await expect(open).toHaveAttribute("aria-expanded", "false");
  await expect(entry).toHaveCount(0);
  await expect(page.locator(".pane-host:not(.hidden) .reader-path")).toContainText("notes.md");
  await page.keyboard.press("F9");
  await expect(entry).toBeVisible();

  await entry.click({ button: "middle" });
  await expect(page.locator(".topbar-context")).not.toContainText("notes.md");
  await expect(open).toHaveCount(0);

  // F1 focuses the tree.
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.keyboard.press("F1");
  await expect(tree(page)).toBeFocused();
});

test("? opens shortcut help outside a terminal", async ({ page }) => {
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.keyboard.press("Shift+Slash");
  await expect(page.getByRole("heading", { name: "Keyboard shortcuts" })).toBeVisible();
  // The sidebar session keys are configurable bindings now, grouped together.
  await expect(page.getByRole("region", { name: "Configurable · Agent" })).toContainText("Duplicate selected agent");
  await expect(page.getByRole("region", { name: "Built-in · Navigation" })).toContainText("Ctrl+sidebar key");
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.keyboard.press("Shift+Slash");
  await expect(page.getByRole("heading", { name: "Keyboard shortcuts" })).toHaveCount(0);
  // Escape also leaves help.
  await page.keyboard.press("Shift+Slash");
  await expect(page.getByRole("heading", { name: "Keyboard shortcuts" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("heading", { name: "Keyboard shortcuts" })).toHaveCount(0);
});

test("the + menu opens a project shell, and a stopped shell shows its action grid", async ({ page }) => {
  await page.getByRole("button", { name: "Add", exact: true }).click();
  await page.getByRole("menuitem", { name: /^Host shell/ }).click();
  await page.getByRole("menuitem", { name: /^E2E-Checkout/ }).click();
  const head = tree(page).getByRole("treeitem").filter({ hasText: "E2E-Checkout" });
  await expect(head).toHaveAttribute("aria-expanded", "true");
  const shell = tree(page)
    .locator(".role-shell[data-session]")
    .filter({ hasNot: page.getByText("E2E-Shell", { exact: true }) })
    .filter({ hasNot: page.getByText("E2E-Other-Shell", { exact: true }) });
  await expect(shell).toHaveCount(1);
  const name = (await shell.getAttribute("data-session"))!;
  await expect(page.getByRole("textbox", { name: `Terminal input for ${name}` })).toBeFocused();

  await shell.click({ button: "right" });
  await page.getByRole("menuitem", { name: /^Stop/ }).click();
  const grid = page.getByRole("group", { name: `${name} is stopped` });
  await expect(grid).toBeVisible();
  await expect(grid.getByRole("button", { name: /^Start/ })).toBeEnabled();

  await grid.getByRole("button", { name: /^Remove shell/ }).click();
  await confirm(page, "Remove shell");
  await expect(tree(page).locator(`[data-session="${name}"]`)).toHaveCount(0);
});

test("dragging the divider moves the tree by the pointer distance below the filter", async ({ page }) => {
  if ((await page.getByRole("region", { name: "Files" }).count()) === 0) await page.keyboard.press("F2");
  const divider = page.getByRole("separator", { name: "Resize workspace tree" });
  const box = (await divider.boundingBox())!;
  const x = box.x + box.width / 2;
  const y = box.y + box.height / 2;
  await page.mouse.move(x, y);
  await page.mouse.down();
  const saved = () => page.evaluate(() => localStorage.getItem("slopworld.preferences.v1"));
  const before = await saved();
  await page.mouse.move(x, y + 12);
  // The drag previews locally: a preference write per pointer move republishes every layer.
  await expect.poll(async () => Math.abs((await divider.boundingBox())!.y - box.y - 12)).toBeLessThan(2);
  expect(await saved()).toBe(before);
  await page.mouse.up();
  await expect.poll(saved).not.toBe(before);
  await expect.poll(async () => Math.abs((await divider.boundingBox())!.y - box.y - 12)).toBeLessThan(2);
});

test("the shared project filter hides browsing roots and project rows without hiding loose shells", async ({
  page,
}) => {
  if ((await page.getByRole("region", { name: "Files" }).count()) === 0) await page.keyboard.press("F2");
  const project = tree(page).getByRole("treeitem").filter({ hasText: "E2E-Checkout" });
  const root = page.locator("aside .browse-heading").filter({ hasText: "E2E-Checkout" });
  await expect(project).toBeVisible();
  await expect(root).toBeVisible();

  const filter = page.getByRole("button", { name: "Filter projects" });
  const [, total] = (await filter.textContent())!.match(/^(\d+)\/\1 projects$/)!;
  await filter.click();
  const toggle = page.getByRole("menuitemcheckbox", { name: "E2E-Checkout", exact: true });
  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-checked", "false");
  await expect(filter).toHaveText(`${Number(total) - 1}/${total} projects`);
  await expect(project).toHaveCount(0);
  await expect(root).toHaveCount(0);
  await expect(row(page, "E2E-Shell")).toBeVisible();

  await toggle.click();
  await page.keyboard.press("Escape");
  await expect(filter).toHaveText(`${total}/${total} projects`);
  await expect(project).toBeVisible();
  await expect(root).toBeVisible();
});

test("the sidebar and palette open the corresponding preset creation forms", async ({ page }) => {
  await page.getByRole("button", { name: "Add", exact: true }).click();
  await page.getByRole("menuitem", { name: "Sandbox preset" }).click();
  const sandbox = page.getByRole("dialog", { name: "New sandbox preset" });
  await sandbox.getByRole("textbox").fill("e2e-sandbox-draft");
  await sandbox.getByRole("button", { name: "Save" }).click();
  await expect(page.getByRole("heading", { name: "e2e-sandbox-draft" })).toBeVisible();

  await page.keyboard.press("Control+Backquote");
  const palette = page.getByRole("dialog", { name: "Command palette" }).getByRole("textbox");
  await palette.fill("Add…");
  await palette.press("Enter");
  await palette.fill("Command preset");
  await palette.press("Enter");
  const command = page.getByRole("dialog", { name: "New command preset" });
  await command.getByRole("textbox").fill("e2e-command-draft");
  await command.getByRole("button", { name: "Save" }).click();
  await expect(page.getByRole("heading", { name: "e2e-command-draft" })).toBeVisible();
});

test("the Git tab lists untracked files under Unstaged for the checkout", async ({ page }) => {
  await page.getByRole("navigation", { name: "Sidebar tabs" }).getByRole("button", { name: "Git" }).click();
  const git = page.getByRole("region", { name: "Git" });
  await expect(git.locator(".browse-heading").filter({ hasText: "E2E-Checkout" })).toBeVisible();
  // No separate Untracked section: untracked files sit under Unstaged, marked "?".
  await expect(git.getByRole("treeitem").filter({ hasText: "Unstaged" })).toBeVisible();
  await expect(git.getByRole("treeitem").filter({ hasText: "Untracked" })).toHaveCount(0);
  await expect(git.locator(".browse-row").filter({ hasText: "editable.txt" })).toBeVisible();
});

test("Search groups matches by checkout and file with line:column", async ({ page }) => {
  await page.getByRole("navigation", { name: "Sidebar tabs" }).getByRole("button", { name: "Search" }).click();
  const search = page.getByRole("region", { name: "Search" });
  await expect(search.getByText("Type a query and press Enter.")).toBeVisible();
  const query = search.getByRole("searchbox", { name: "Search files" });
  await query.fill("second line");
  await query.press("Enter");
  await expect(search.locator(".browse-row").filter({ hasText: "editable.txt" })).toBeVisible();
  await expect(search.locator(".search-match").filter({ hasText: "second line" })).toContainText("2:1");

  await query.fill("no-such-text-anywhere");
  await query.press("Enter");
  await expect(search.getByText("No results.")).toBeVisible();
});

test("Files header folds every checkout and filters dotfiles and Git-ignored files", async ({ page }) => {
  if ((await page.getByRole("region", { name: "Files" }).count()) === 0) await page.keyboard.press("F2");
  const files = page.getByRole("region", { name: "Files" });
  const root = files.locator(".browse-heading").filter({ hasText: "E2E-Checkout" });
  if ((await root.getAttribute("aria-expanded")) !== "true") await root.click();

  await files.getByRole("button", { name: "Fold all.", exact: true }).click();
  await expect(root).toHaveAttribute("aria-expanded", "false");
  await files.getByRole("button", { name: "Unfold all.", exact: true }).click();
  await expect(root).toHaveAttribute("aria-expanded", "true");

  const filter = files.getByRole("button", { name: /Click to (change the filters|choose which files to show)\./ });
  await filter.click();
  const dotfiles = page.getByRole("menuitemcheckbox", { name: "Dotfiles" });
  const before = await dotfiles.getAttribute("aria-checked");
  await dotfiles.click();
  await expect(dotfiles).toHaveAttribute("aria-checked", before === "true" ? "false" : "true");
  await page.keyboard.press("Escape");
  // Middle-click shows everything again.
  await filter.click({ button: "middle" });
  await expect(files.getByRole("button", { name: /All files shown\./ })).toBeVisible();
});

async function runCommand(page: Page, title: string) {
  await page.keyboard.press("Control+Backquote");
  const dialog = page.getByRole("dialog", { name: "Command palette" });
  await dialog.getByRole("textbox").fill(title);
  await dialog.getByText(title, { exact: true }).click();
}

test("View: Filter Projects shows a hidden sidebar and opens its project filter", async ({ page }) => {
  const filter = page.getByRole("button", { name: "Filter projects" });
  await runCommand(page, "View: Toggle Sidebar");
  await expect(filter).toBeHidden();
  try {
    await runCommand(page, "View: Filter Projects");
    await expect(filter).toBeVisible();
    await expect(page.getByRole("menuitemcheckbox", { name: "E2E-Checkout", exact: true })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.getByRole("menuitemcheckbox", { name: "E2E-Checkout", exact: true })).toBeHidden();
  } finally {
    if (!(await filter.isVisible())) await runCommand(page, "View: Toggle Sidebar");
  }
});

test("Files rows take the catalog icon: names before the longest extension, dotfiles by name only", async ({
  page,
}) => {
  const folder = join(dirname(process.env.SLOPWORLD_E2E_EDIT_FILE!), "icon-probe");
  const svg = fileURLToPath(new URL("../../assets/fileicons/svg", import.meta.url));
  const url = async (icon: string) =>
    `data:image/svg+xml,${encodeURIComponent(await readFile(join(svg, `${icon}.svg`), "utf8"))}`;
  // `FileIcons.Pick`: the name table wins (package.json, Cargo.lock, README.md), then the
  // longest extension (tar.gz before gz), else a plain page; a leading dot starts no extension.
  const cases: Record<string, string> = {
    "package.json": "nodejs",
    "Cargo.lock": "lock",
    "README.md": "readme",
    "readme.md": "readme",
    "notes.json": "json",
    "tool.py": "python",
    "bundle.tar.gz": "zip",
    "unknown.xyz": "document",
    ".gitignore": "git",
    ".md": "document",
    Makefile: "makefile",
  };
  await mkdir(folder, { recursive: true });
  for (const name of Object.keys(cases)) await writeFile(join(folder, name), "");
  // The page loaded before the folder existed; list it afresh.
  await page.reload();
  await expect(page.locator(".status")).toHaveText("connected");
  if ((await page.getByRole("region", { name: "Files" }).count()) === 0) await page.keyboard.press("F2");
  const files = page.getByRole("region", { name: "Files" });
  const filter = files.getByRole("button", { name: /Click to (change the filters|choose which files to show)\./ });
  const dotfiles = page.getByRole("menuitemcheckbox", { name: "Dotfiles" });
  let shown: string | null = null;
  try {
    // Show dotfiles for `.gitignore` and `.md`.
    await filter.click();
    shown = await dotfiles.getAttribute("aria-checked");
    if (shown !== "true") await dotfiles.click();
    await page.keyboard.press("Escape");
    const root = files.locator(".browse-heading").filter({ hasText: "E2E-Checkout" });
    if ((await root.getAttribute("aria-expanded")) !== "true") await root.click();
    const dir = files.locator(".browse-row").filter({ hasText: "icon-probe" });
    await expect(dir).toBeVisible({ timeout: 10_000 });
    await expect(dir.locator("img.browse-file-icon")).toHaveAttribute("src", await url("folder-base"));
    if ((await dir.getAttribute("aria-expanded")) !== "true") await dir.click();
    for (const [name, icon] of Object.entries(cases)) {
      const row = files.locator(".browse-row").filter({ has: page.getByText(name, { exact: true }) });
      await expect(row.locator("img.browse-file-icon"), name).toHaveAttribute("src", await url(icon));
    }
  } finally {
    if (shown !== null && shown !== "true") {
      await filter.click();
      await dotfiles.click();
      await page.keyboard.press("Escape");
    }
    await rm(folder, { recursive: true, force: true });
  }
});

test("on a narrow screen the top bar folds the floating sidebar and the tools row", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 760 });
  const sidebar = page.locator("aside.sidebar");
  const topbar = page.locator(".topbar");
  await expect(sidebar).toBeVisible();
  // Floating under the top bar: the workspace keeps the full width beneath it.
  const column = await page.locator(".workspace-column").boundingBox();
  expect(column?.x).toBe(0);
  expect(column?.width).toBe(390);
  const bar = (await topbar.boundingBox())!;
  expect(Math.abs((await sidebar.boundingBox())!.y - (bar.y + bar.height))).toBeLessThanOrEqual(1);

  // The sidebar toggle leads the bar; the tools wait behind the button at its end.
  const fold = topbar.getByRole("button", { name: "Hide sidebar" });
  expect((await fold.boundingBox())!.x).toBeLessThan(bar.x + 40);
  const tools = topbar.getByRole("button", { name: "Tools" });
  const settings = topbar.getByRole("button", { name: "Settings" });
  await expect(settings).toBeHidden();
  await tools.click();
  await expect(tools).toHaveAttribute("aria-expanded", "true");
  await expect(settings).toBeVisible();
  expect((await settings.boundingBox())!.y).toBeGreaterThanOrEqual(bar.y + bar.height);
  await tools.click();
  await expect(settings).toBeHidden();

  await fold.click();
  await expect(sidebar).toBeHidden();
  await topbar.getByRole("button", { name: "Show sidebar" }).click();
  await expect(sidebar).toBeVisible();

  // Picking an agent shows it and folds the sidebar out of its way.
  await row(page, "E2E-Shell").click();
  await expect(sidebar).toBeHidden();
  await expect(page.locator(".topbar-context")).toContainText("E2E-Shell");

  // A wide window keeps the tools in the bar and needs neither toggle.
  await page.setViewportSize({ width: 1280, height: 760 });
  await expect(topbar.getByRole("button", { name: "Show sidebar" })).toBeHidden();
  await expect(topbar.getByRole("button", { name: "Tools" })).toBeHidden();
  await expect(settings).toBeVisible();
});

test("a row's action button leaves with the pointer once the tree loses focus", async ({ page }) => {
  const actions = row(page, "E2E-Shell").getByRole("button", { name: "Actions for E2E-Shell" });
  await row(page, "E2E-Shell").hover();
  await expect(actions).toBeVisible();
  await tree(page).focus();
  await page.mouse.move(600, 400);
  // The keyboard cursor keeps it while the tree has focus.
  await expect(tree(page).locator(".cursor .agent-more")).toBeVisible();
  await page.locator(".topbar-button[aria-label='Settings']").focus();
  await expect(tree(page).locator(".agent-more:visible")).toHaveCount(0);
});
