import { mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { allFiles, openAllFiles, openCheckout, openCode, openNotes } from "./codeScreen";
import { expect, openClient, openHostShell, openNew, type Page, test } from "./fixtures";

// Wave 3: the agent list, the Code screen and its open files, keys and the stopped grid.

test.beforeEach(async ({ page }) => {
  await openClient(page);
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

  // Device preferences save after a short debounce; let the fold reach the daemon.
  const stored = page.waitForResponse(
    (response) =>
      response.request().method() === "PUT" &&
      new URL(response.url()).pathname.startsWith("/api/client/preferences/") &&
      !!response.request().postDataBuffer()?.includes("sidebarFolds"),
  );
  await head.click();
  await expect(head).toHaveAttribute("aria-expanded", "false");
  expect((await stored).ok()).toBe(true);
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
  await expect(row(page, "E2E-Shell")).toBeVisible();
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
  await expect(page.locator(".pane-head")).toContainText(first!);

  // F12 leaves the focused terminal and brings the last one back.
  await page.keyboard.press("F12");
  await expect(page.locator(".pane-host:not(.hidden) .terminal-view")).toHaveCount(0);
  await page.keyboard.press("F12");
  await expect(page.locator(".pane-host:not(.hidden) .terminal-view")).toHaveCount(1);
});

test("Code covers the terminals and lists open files; the agent list stays", async ({ page }) => {
  await row(page, "E2E-Shell").click();
  const code = await openCode(page);
  await expect(page.locator(".terminal-view:visible")).toHaveCount(0);
  await expect(tree(page)).toBeVisible();
  await page.keyboard.press("F2");
  await expect(code).toBeHidden();
  await expect(page.locator(".terminal-view:visible")).toHaveCount(1);

  // Opening a file adds a preview row to the Open list, not a tab strip.
  await openNotes(page);
  const open = code.getByRole("button", { name: /^Open \d/ });
  await expect(open).toHaveAttribute("aria-expanded", "true");
  const entry = code.locator("[data-pane]").filter({ hasText: "notes.md" });
  await expect(entry).toHaveClass(/\bpreview\b/);
  await expect(page.locator(".group-header, .tabs, [role=tab]")).toHaveCount(0);
  await expect(page.locator(".pane-host:not(.hidden) .reader-path")).toContainText("notes.md");
  // The pane names its file; the top bar does not repeat it.
  await expect(page.locator(".topbar-context")).toBeEmpty();

  await entry.dblclick();
  await expect(entry).not.toHaveClass(/\bpreview\b/);

  // F9 folds the Open list without closing anything.
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.keyboard.press("F9");
  await expect(open).toHaveAttribute("aria-expanded", "false");
  await expect(entry).toHaveCount(0);
  await expect(page.locator(".pane-host:not(.hidden) .reader-path")).toContainText("notes.md");
  await page.keyboard.press("F9");
  await expect(entry).toBeVisible();

  // Beside the shell, then back in Code.
  await page.getByRole("button", { name: /^Beside / }).click();
  await expect(code).toBeHidden();
  await expect(page.locator(".terminal-view:visible")).toHaveCount(1);
  await expect(page.locator(".reader-path:visible")).toContainText("notes.md");
  await page.getByRole("button", { name: "Open in Code" }).click();
  await expect(code).toBeVisible();

  await entry.click({ button: "middle" });
  await expect(page.locator(".reader-path:visible")).toHaveCount(0);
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
  await expect(page.getByRole("region", { name: "Built-in · Navigation" })).toContainText("Ctrl+screen key");
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.keyboard.press("Shift+Slash");
  await expect(page.getByRole("heading", { name: "Keyboard shortcuts" })).toHaveCount(0);
  // Escape also leaves help.
  await page.keyboard.press("Shift+Slash");
  await expect(page.getByRole("heading", { name: "Keyboard shortcuts" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("heading", { name: "Keyboard shortcuts" })).toHaveCount(0);
});

test("the New menu opens a project shell, and a stopped shell shows its action grid", async ({ page }) => {
  await openHostShell(page, "E2E-Checkout");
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

test("the shared project filter hides browsing roots and project rows without hiding loose shells", async ({
  page,
}) => {
  await openCode(page);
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
  await openNew(page, "~");
  await page.getByRole("menuitem", { name: /^Library/ }).click();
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

test("Code lists untracked files under Unstaged for the checkout", async ({ page }) => {
  const git = await openCheckout(page);
  // No separate Untracked section: untracked files sit under Unstaged, marked "?".
  await expect(git.getByRole("treeitem").filter({ hasText: "Unstaged" })).toBeVisible();
  await expect(git.getByRole("treeitem").filter({ hasText: "Untracked" })).toHaveCount(0);
  await expect(git.locator(".browse-row").filter({ hasText: "editable.txt" })).toBeVisible();
});

test("Search groups matches by checkout and file with line:column", async ({ page }) => {
  await page.keyboard.press("F4");
  const search = page.getByRole("complementary", { name: "Code" });
  const query = search.getByRole("searchbox", { name: "Search files" });
  await query.fill("second line");
  await query.press("Enter");
  await expect(search.locator(".browse-row").filter({ hasText: "editable.txt" })).toBeVisible();
  await expect(search.locator(".search-match").filter({ hasText: "second line" })).toContainText("2:1");

  await query.fill("no-such-text-anywhere");
  await query.press("Enter");
  await expect(search.getByText("No results.")).toBeVisible();
});

test("Code starts folded, and its switch shows files or changes", async ({ page }) => {
  const code = await openCode(page);
  const root = code.locator(".browse-heading").filter({ hasText: "E2E-Checkout" });
  await expect(root).toHaveAttribute("aria-expanded", "false");
  // A folded checkout still counts its changes.
  await expect(root.locator(".browse-tail")).toHaveText(/\d/);
  await root.click();

  const pick = (name: string) => code.getByRole("group", { name: "Show in checkouts" }).getByRole("button", { name });
  const section = code.getByRole("treeitem").filter({ hasText: /^Unstaged/ });
  await expect(pick("Git")).toHaveAttribute("aria-pressed", "true");
  await expect(section).toBeVisible();
  await expect(allFiles(page)).toHaveCount(0);

  const saved = page.waitForResponse(
    (reply) => reply.request().method() === "PUT" && reply.url().includes("/api/client/preferences/"),
  );
  await pick("Files").click();
  await expect(pick("Files")).toHaveAttribute("aria-pressed", "true");
  await expect(allFiles(page).locator(".browse-row").filter({ hasText: "editable.txt" })).toBeVisible();
  await expect(section).toHaveCount(0);

  // The device keeps the switch; the folds start over.
  expect((await saved).ok()).toBe(true);
  await page.reload();
  await openCode(page);
  await expect(pick("Files")).toHaveAttribute("aria-pressed", "true");
  await expect(root).toHaveAttribute("aria-expanded", "false");
});

test("Code's header folds every checkout and filters dotfiles and Git-ignored files", async ({ page }) => {
  const files = await openCheckout(page, "Files");
  const root = files.locator(".browse-heading").filter({ hasText: "E2E-Checkout" });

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
  // File icons: the name table wins (package.json, Cargo.lock, README.md), then the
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
  let files = await openCheckout(page, "Files");
  const filter = files.getByRole("button", { name: /Click to (change the filters|choose which files to show)\./ });
  const dotfiles = page.getByRole("menuitemcheckbox", { name: "Dotfiles" });
  let shown: string | null = null;
  try {
    // Show dotfiles for `.gitignore` and `.md`.
    await filter.click();
    shown = await dotfiles.getAttribute("aria-checked");
    if (shown !== "true") await dotfiles.click();
    await page.keyboard.press("Escape");
    files = await openAllFiles(page);
    const dir = files.locator(".browse-row").filter({ hasText: "icon-probe" });
    await expect(dir).toBeVisible({ timeout: 60_000 });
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

test("on a narrow screen the bottom bar opens the agent list and the screens", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 760 });
  const sidebar = page.locator("aside.sidebar");
  const bar = page.locator(".bottom-bar");
  await expect(sidebar).toBeHidden();
  await expect(bar.getByRole("button")).toHaveCount(5);

  // The list covers the workspace; picking an agent shows it with the running ones below.
  await bar.getByRole("button", { name: "Agents" }).click();
  await expect(sidebar).toBeVisible();
  await expect.poll(async () => (await sidebar.boundingBox())?.width).toBe(390);
  await row(page, "E2E-Shell").click();
  await expect(sidebar).toBeHidden();
  await expect(page.locator(".topbar-context")).toContainText("E2E-Shell");
  await expect(page.locator(".agent-strip [aria-current=true]")).toContainText("E2E-Shell");

  // The list only covers the screen under it: that screen's button brings it back.
  for (const name of [/^Queue/, /^Board/]) {
    const button = bar.getByRole("button", { name });
    await button.click();
    await expect(button).toHaveAttribute("aria-current", "page");
    await bar.getByRole("button", { name: "Agents" }).click();
    await expect(sidebar).toBeVisible();
    await button.click();
    await expect(sidebar).toBeHidden();
    await expect(button).toHaveAttribute("aria-current", "page");
  }

  // Code shows its list, then the file with a way back.
  await bar.getByRole("button", { name: "Command palette" }).click();
  await page
    .getByRole("dialog", { name: "Command palette" })
    .locator(".palette-item")
    .filter({ hasText: /^Code/ })
    .click();
  await openNotes(page);
  const code = page.getByRole("complementary", { name: "Code" });
  await expect(code).toBeHidden();
  await page.getByRole("button", { name: "Back", exact: true }).click();
  await expect(code).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(390);

  // A wide window has the names in the top bar.
  await page.setViewportSize({ width: 1280, height: 760 });
  await expect(bar).toHaveCount(0);
  await expect(page.locator(".topbar").getByRole("button", { name: "Settings" })).toBeVisible();
});

test("on a narrow screen the open agent list takes the keyboard from the terminal under it", async ({ page }) => {
  await page.setViewportSize({ width: 700, height: 760 });
  const agents = page.locator(".bottom-bar").getByRole("button", { name: "Agents" });
  const filter = page.getByRole("searchbox", { name: "Filter agents" });
  const input = page.getByRole("textbox", { name: "Terminal input for E2E-Shell" });
  await agents.click();
  await row(page, "E2E-Shell").click();
  await expect(input).toBeFocused();

  await agents.click();
  await expect(filter).toBeFocused();
  await expect(page.locator(".workspace-column")).toHaveAttribute("inert");
  await page.keyboard.type("ls");
  await expect(filter).toHaveValue("ls");
  await filter.fill("");

  // Closing the list, or picking from it, gives the terminal its input back.
  await agents.click();
  await expect(input).toBeFocused();
  await agents.click();
  await expect(filter).toBeFocused();
  await row(page, "E2E-Shell").click();
  await expect(input).toBeFocused();
});

test("F1 focuses the agent list where it was hidden, and Filter Projects opens it", async ({ page }) => {
  // On a wide window as the sidebar.
  await page.getByRole("button", { name: "Hide agents" }).click();
  await expect(page.locator("aside.sidebar")).toBeHidden();
  await page.keyboard.press("F1");
  await expect(tree(page)).toBeFocused();

  // On a narrow one over the pane.
  await page.setViewportSize({ width: 700, height: 760 });
  await expect(page.locator("aside.sidebar")).toBeHidden();
  await page.keyboard.press("F1");
  await expect(tree(page)).toBeFocused();
  await page.locator(".bottom-bar").getByRole("button", { name: "Agents" }).click();
  await expect(page.locator("aside.sidebar")).toBeHidden();

  await page.keyboard.press("Control+`");
  const palette = page.getByRole("dialog", { name: "Command palette" });
  await palette.getByRole("textbox").fill("View: Filter Projects");
  await palette.getByText("View: Filter Projects", { exact: true }).click();
  await expect(page.locator("aside.sidebar")).toBeVisible();
  await expect(page.getByRole("menu")).toBeVisible();
});

test("on a narrow screen what the agent list opens is shown, not left behind it", async ({ page }) => {
  await page.setViewportSize({ width: 700, height: 760 });
  const agents = page.locator(".bottom-bar").getByRole("button", { name: "Agents" });
  const sidebar = page.locator("aside.sidebar");
  const context = page.locator(".topbar-context");

  // Enter on the row under the cursor.
  await agents.click();
  await row(page, "E2E-Shell").click({ button: "right" });
  await page.keyboard.press("Escape");
  await tree(page).focus();
  await page.keyboard.press("Enter");
  await expect(sidebar).toBeHidden();
  await expect(context).toContainText("E2E-Shell");

  // A shell from the list's New menu.
  await agents.click();
  await openHostShell(page, "~");
  await expect(sidebar).toBeHidden();
  await expect(page.getByRole("textbox", { name: /^Terminal input for / })).toBeFocused();
});

test("on a narrow screen the agent list covers an open card", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 760 });
  const bar = page.locator(".bottom-bar");
  await bar.getByRole("button", { name: /^Board/ }).click();
  // Stands in for a card's window: the same layer, without needing a board.
  await page.locator(".board-view").evaluate((view) => {
    const backdrop = document.createElement("div");
    backdrop.className = "card-window-backdrop";
    view.append(backdrop);
  });
  await bar.getByRole("button", { name: "Agents" }).click();
  await expect(page.locator("aside.sidebar")).toBeVisible();
  const top = await page.evaluate(() => !!document.elementFromPoint(195, 380)?.closest("aside.sidebar"));
  expect(top).toBe(true);
});

test.describe("on a phone", () => {
  test.use({ viewport: { width: 390, height: 760 }, hasTouch: true, isMobile: true });

  test("the palette is a sheet with its field at the bottom, and raises no keyboard by itself", async ({ page }) => {
    const box = page.locator(".bottom-bar").getByRole("button", { name: "Command palette" });
    await box.tap();
    const dialog = page.getByRole("dialog", { name: "Command palette" });
    const field = dialog.getByRole("textbox");
    await expect(dialog).toBeFocused();
    // An attached keyboard works without a tap on the field.
    await page.keyboard.press("ArrowDown");
    await expect(dialog.locator(".palette-item").nth(1)).toContainClass("selected");
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await box.tap();
    await expect(dialog).toBeFocused();
    const [sheet, input] = [(await dialog.boundingBox())!, (await field.boundingBox())!];
    expect([sheet.x, sheet.width, Math.round(sheet.y + sheet.height)]).toEqual([0, 390, 760]);
    expect(input.y).toBeGreaterThan((await dialog.locator(".palette-list").boundingBox())!.y);
    await dialog.getByRole("button", { name: "Agents" }).tap();
    await dialog.locator(".palette-item").filter({ hasText: "E2E-Shell" }).first().tap();
    await expect(dialog).toBeHidden();
    await expect(page.locator(".topbar-context")).toContainText("E2E-Shell");
    // Nothing that takes text has focus, so the soft keyboard stays down.
    expect(await page.evaluate(() => document.activeElement?.matches("input, textarea") ?? false)).toBe(false);
  });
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
