import { openNotes } from "./codeScreen";
import { expect, openClient, type Page, test } from "./fixtures";

// The workspace shell: view history, Ctrl+screen key, the rebindable sidebar session
// keys, the top bar's item menu and the per-page Settings commands.

test.beforeEach(async ({ page }) => {
  await openClient(page);
});

const tree = (page: Page) => page.getByRole("tree", { name: "Agents" });
const screen = (page: Page, name: RegExp) =>
  page.getByRole("navigation", { name: "Screens" }).getByRole("button", { name });

async function palette(page: Page, title: string) {
  await page.keyboard.press("Control+`");
  const dialog = page.getByRole("dialog", { name: "Command palette" });
  await dialog.getByRole("textbox").fill(title);
  await dialog.getByText(title, { exact: true }).click();
}

test("View: Back and Forward and Ctrl+screen key return to earlier views", async ({ page }) => {
  await openNotes(page);
  await expect(page.locator(".pane-host:not(.hidden) .reader-path")).toContainText("notes.md");

  await screen(page, /^Library/).click();
  await expect(screen(page, /^Library/)).toHaveAttribute("aria-current", "page");
  await palette(page, "View: Back");
  await expect(screen(page, /^Code/)).toHaveAttribute("aria-current", "page");
  await expect(page.locator(".pane-host:not(.hidden) .reader-path")).toContainText("notes.md");
  await palette(page, "View: Forward");
  await expect(screen(page, /^Library/)).toHaveAttribute("aria-current", "page");

  // Ctrl+F2 shows Code's last target from anywhere.
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.keyboard.press("Shift+Slash");
  await expect(page.locator(".topbar-context")).toContainText("Keyboard shortcuts");
  await page.keyboard.press("Control+F2");
  await expect(screen(page, /^Code/)).toHaveAttribute("aria-current", "page");
  await expect(page.locator(".pane-host:not(.hidden) .reader-path")).toContainText("notes.md");
});

test("tree session keys run only with the tree focused, and a pane header opens the item menu", async ({ page }) => {
  const shell = tree(page)
    .locator("[data-session]")
    .filter({ has: page.getByText("E2E-Shell", { exact: true }) });
  await shell.click();
  await expect(page.locator(".pane-head")).toContainText("E2E-Shell");

  // L typed into a field is not a shortcut; L in the tree labels the row. (Typing
  // into the shared shell's terminal would leave input behind for later tests.)
  await page.keyboard.press("Control+`");
  const search = page.getByRole("dialog", { name: "Command palette" }).getByRole("textbox");
  await search.press("l");
  await expect(search).toHaveValue("l");
  await expect(page.getByRole("dialog", { name: "Change session label" })).toHaveCount(0);
  await page.keyboard.press("Escape");
  await page.keyboard.press("F1");
  await page.keyboard.press("l");
  const label = page.getByRole("dialog", { name: "Change session label" });
  await expect(label).toBeVisible();
  await label.getByRole("button", { name: "Cancel" }).click();

  await page.locator(".pane-head").click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: "Edit label" })).toBeVisible();
  await page.keyboard.press("Escape");
});

test("the palette has a command per Settings page and the View names", async ({ page }) => {
  await palette(page, "Settings: Appearance - Terminal");
  await expect(page.locator(".settings-page h2")).toHaveText("Appearance › Terminal");
  await page.keyboard.press("Control+`");
  const dialog = page.getByRole("dialog", { name: "Command palette" });
  await dialog.getByRole("textbox").fill("View: Toggle");
  for (const title of [
    "View: Toggle Board",
    "View: Toggle Sidebar",
    "View: Toggle Terminal",
    "View: Toggle Open files",
  ]) {
    await expect(dialog.getByText(title, { exact: true })).toBeVisible();
  }
});

test("the box opens the palette over it, and a first character picks what it lists", async ({ page }) => {
  await tree(page).locator("[data-session]").filter({ hasText: "E2E-Shell" }).click();
  const box = page.locator(".topbar").getByRole("button", { name: "Command palette" });
  const place = (await box.boundingBox())!;
  await box.click();
  const dialog = page.getByRole("dialog", { name: "Command palette" });
  const query = dialog.getByRole("textbox");
  await expect(query).toBeFocused();
  const over = (await dialog.boundingBox())!;
  expect(over.y).toBeCloseTo(place.y, 0);
  expect(over.x).toBeLessThanOrEqual(place.x);
  expect(over.x + over.width).toBeGreaterThanOrEqual(place.x + place.width);

  // At rest: the focused session's actions, then what to create and where to go.
  const groups = dialog.locator(".palette-group");
  await expect(groups.first()).toHaveText("E2E-Shell");
  await expect(groups.filter({ hasText: /^New in / })).toHaveCount(1);
  await expect(groups.last()).toHaveText("Go to");

  const scope = (name: string) => dialog.getByRole("group", { name: "Search in" }).getByRole("button", { name });
  await query.fill("@shell");
  await expect(scope("Agents")).toHaveAttribute("aria-pressed", "true");
  await expect(dialog.locator(".palette-title").first()).toContainText("Shell");
  // A tab keeps what was typed.
  await scope("Commands").click();
  await expect(query).toHaveValue(">shell");
  await expect(query).toBeFocused();
  await query.fill("+");
  await expect(dialog.locator(".palette-item").filter({ hasText: "Host shell" })).toBeVisible();
  await query.fill("e2e-shell");
  await expect(dialog.locator(".palette-item").first()).toContainText("E2E-Shell");
  await query.press("Enter");
  await expect(dialog).toBeHidden();
  await expect(page.locator(".pane-head")).toContainText("E2E-Shell");
});

test("the palette lists recent commands first and keeps a level's filter when going back", async ({ page }) => {
  await palette(page, "View: Zoom In");
  await palette(page, "View: Zoom Out");
  await page.keyboard.press("Control+`");
  const dialog = page.getByRole("dialog", { name: "Command palette" });
  await expect(dialog.locator(".palette-group").filter({ hasText: "Recently" })).toBeVisible();
  await dialog.getByRole("textbox").fill(">");
  await expect(dialog.locator(".palette-group").first()).toHaveText("Recently");
  await expect(dialog.locator(".palette-item").first()).toContainText("View: Zoom Out");
  await expect(dialog.locator(".palette-item").nth(1)).toContainText("View: Zoom In");

  // A picker opens as a level with its prompt; Escape returns with the query kept.
  const query = dialog.getByRole("textbox");
  await query.fill("project edit");
  await expect(dialog.locator(".palette-item").first()).toContainText("Project: Edit");
  await query.press("Enter");
  await expect(dialog.locator(".palette-prompt")).toHaveText("Project: Edit:");
  await expect(dialog.locator(".palette-item").filter({ hasText: "E2E" }).first()).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog.locator(".palette-prompt")).toHaveCount(0);
  await expect(dialog.getByRole("textbox")).toHaveValue("project edit");
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
});

test("the SlopWorld mark's menu and Help: Hint show the persona core's bubble", async ({ page }) => {
  const bubble = page.locator(".bubble");
  await page.getByRole("button", { name: "Daemon status" }).click();
  await page.getByRole("menuitem", { name: "Hint", exact: true }).click();
  await expect(bubble).toBeVisible();
  await expect(bubble).not.toHaveText("");
  // Up to four tips, three seconds each.
  await expect(bubble).toBeHidden({ timeout: 60_000 });
  await palette(page, "Help: Hint");
  await expect(bubble).toBeVisible();
  const box = (await bubble.boundingBox())!;
  const mark = (await page.locator(".host-mark").boundingBox())!;
  expect(box.y).toBeGreaterThanOrEqual(mark.y + mark.height);
});

test("a newer client build marks the host and heads its menu with Reload", async ({ page }) => {
  test.skip(!!process.env.SLOPWORLD_E2E_PREVIEW, "A bundle has no source modules to import");
  const host = page.getByRole("button", { name: "Daemon status" });
  await host.click();
  await expect(page.getByRole("menuitem", { name: "Hint", exact: true })).toBeVisible();
  await expect(page.getByRole("menuitem", { name: /^Update available/ })).toHaveCount(0);
  await page.keyboard.press("Escape");

  await page.evaluate(async () => {
    const module = "/src/app/bundleUpdates.ts";
    const { clientUpdate } = await import(module);
    clientUpdate.set(true);
  });
  await expect(host).toHaveAccessibleName("Daemon status, update available");
  await host.click();
  await expect(page.getByRole("menuitem").first()).toHaveText("Update available · Reload");
  const reloaded = page.waitForEvent("load");
  await page.getByRole("menuitem", { name: /^Update available/ }).click();
  await reloaded;
  await expect(host).toHaveAccessibleName("Daemon status");
});

test("Space ticks a palette checklist row in place", async ({ page }) => {
  await palette(page, "View: Filter Agents by Status");
  const dialog = page.getByRole("dialog", { name: "Command palette" });
  await expect(dialog.locator(".palette-prompt")).toHaveText("View: Filter Agents by Status:");
  const row = (label: string) => dialog.locator(".palette-item").filter({ hasText: label });
  await expect(row("All").locator(".palette-tick")).toHaveAttribute("aria-label", "Selected");
  await dialog.getByRole("textbox").press("Space");
  // The rows are read again and the selection stays on the ticked row.
  await expect(row("All").locator(".palette-tick")).toHaveAttribute("aria-label", "Unselected");
  await expect(row("All")).toHaveClass(/selected/);
  await expect(dialog.locator(".palette-prompt")).toHaveText("View: Filter Agents by Status:");
  await dialog.getByRole("textbox").press("Space");
  await expect(row("All").locator(".palette-tick")).toHaveAttribute("aria-label", "Selected");
  await page.keyboard.press("Escape");
  await expect(dialog.locator(".palette-prompt")).toHaveCount(0);
  await expect(dialog.getByRole("textbox")).toHaveValue("View: Filter Agents by Status");
});

test("Ctrl+` pressed again closes the palette and gives the terminal its keyboard back", async ({ page }) => {
  await tree(page).locator('[data-session="E2E-Shell"]').click();
  const input = page.getByRole("textbox", { name: "Terminal input for E2E-Shell" });
  await expect(input).toBeFocused();
  await page.keyboard.press("Control+`");
  await expect(page.getByRole("dialog", { name: "Command palette" }).getByRole("textbox")).toBeFocused();
  await page.keyboard.press("Control+`");
  await expect(page.getByRole("dialog", { name: "Command palette" })).toHaveCount(0);
  await expect(input).toBeFocused();
});

test("Alt+Shift+O reaches a notice's button, and focus returns to the terminal", async ({ page }) => {
  // The browser refuses a write without a gesture, so the notice offers Copy.
  await page.evaluate(() => {
    const written: string[] = [];
    Object.assign(window, { written });
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: {
        writeText: async (text: string) => {
          if (!document.activeElement?.closest(".notice")) throw new DOMException("refused", "NotAllowedError");
          written.push(text);
        },
      },
    });
  });
  await tree(page).locator('[data-session="E2E-Shell"]').click();
  const input = page.getByRole("textbox", { name: "Terminal input for E2E-Shell" });
  await expect(input).toBeFocused();
  const copy = async () => {
    await page.keyboard.type("printf '\\033]52;c;aGk=\\a'");
    await page.keyboard.press("Enter");
    const notice = page.locator(".notice").filter({ hasText: "wants to copy" });
    await expect(notice).toBeVisible();
    await page.keyboard.press("Alt+Shift+O");
    await expect(notice.getByRole("button", { name: "Copy" })).toBeFocused();
    return notice;
  };

  const notice = await copy();
  await page.keyboard.press("Enter");
  await expect(notice).toHaveCount(0);
  await expect(input).toBeFocused();
  expect(await page.evaluate(() => (window as unknown as { written: string[] }).written)).toEqual(["hi"]);

  // Escape dismisses it without running the button.
  const second = await copy();
  await page.keyboard.press("Escape");
  await expect(second).toHaveCount(0);
  await expect(input).toBeFocused();
});
