import { expect, runPaletteCommand, test } from "./fixtures";

interface IndexedPage {
  id: string;
  label: string;
  parent?: string;
  hasComponent: boolean;
  search: string[];
}

test("Every settings page's search list names exactly the titles and labels it shows", async ({ page }) => {
  test.setTimeout(120_000);
  await page.goto(process.env.SLOPWORLD_E2E_URL!);
  await expect(page.locator(".status")).toHaveText("connected");
  // The dev server hands out the same module the app runs.
  const pages: IndexedPage[] = await page.evaluate(async () => {
    const module = "/src/views/settings/pages.tsx";
    const { settingsPages } = await import(/* @vite-ignore */ module);
    return settingsPages.map(
      (entry: { id: string; label: string; parent?: string; component?: unknown; search?: { label: string }[] }) => ({
        id: entry.id,
        label: entry.label,
        parent: entry.parent,
        hasComponent: !!entry.component,
        search: (entry.search ?? []).map((item) => item.label),
      }),
    );
  });
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  const nav = page.getByRole("navigation", { name: "Settings pages" }).getByRole("button");
  const rendered = () =>
    page.locator(".settings-page").evaluate((root) =>
      [...root.querySelectorAll("h3, .form-row-label")]
        .filter((node) => !node.closest("[data-search-skip]"))
        .map((node) => {
          let text = "";
          for (const child of node.childNodes) if (child.nodeType === 3) text += child.textContent;
          return text.trim() || (node.textContent ?? "").trim();
        }),
    );
  for (const [index, entry] of pages.entries()) {
    if (!entry.hasComponent) continue;
    await nav.nth(index).click();
    await expect(page.locator(".settings-page h2")).toHaveText(
      entry.parent ? `${pages.find((other) => other.id === entry.parent)?.label} › ${entry.label}` : entry.label,
    );
    const expected = [...new Set(entry.search)].sort();
    await expect.poll(async () => [...new Set(await rendered())].sort(), { message: entry.id }).toEqual(expected);
  }
});

test("Settings search lists matches, lands on the row and clears with Escape", async ({ page }) => {
  await page.goto(process.env.SLOPWORLD_E2E_URL!);
  await expect(page.locator(".status")).toHaveText("connected");
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  const search = page.getByRole("searchbox", { name: "Search settings" });
  const results = page.getByRole("listbox", { name: "Matching settings" });

  await page.locator(".settings-page h2").click();
  await page.keyboard.press("Alt+f");
  await expect(search).toBeFocused();
  await search.fill("zone");
  await expect(results.getByRole("option").first()).toContainText("Time zone");
  await expect(results.getByRole("option").first()).toContainText("General › Locale");
  await search.press("Enter");
  await expect(page.locator(".settings-page h2")).toHaveText("General");
  const row = page.locator(".form-row", { has: page.locator(".form-row-label", { hasText: /^Time zone$/ }) });
  await expect(row).toHaveClass(/settings-flash/);
  await expect(row).toBeInViewport();

  await search.fill("no such setting at all");
  await expect(results).toContainText("No matching settings");
  await search.press("Escape");
  await expect(search).toHaveValue("");
  await expect(
    page.getByRole("navigation", { name: "Settings pages" }).getByRole("button", { name: "About" }),
  ).toBeVisible();

  // Arrow keys move the selection; a click opens a page result without a row to land on.
  await search.fill("ssh");
  await search.press("ArrowDown");
  await search.press("ArrowUp");
  await search.press("Enter");
  await expect(page.locator(".settings-page h2")).toHaveText("Sandbox");
  await expect(page.locator(".settings-flash")).toContainText("SSH");
});

test("Find Setting in the palette opens Settings on the row", async ({ page }) => {
  await page.goto(process.env.SLOPWORLD_E2E_URL!);
  await expect(page.locator(".status")).toHaveText("connected");
  await runPaletteCommand(page, "Settings: Find Setting…");
  const dialog = page.getByRole("dialog", { name: "Command palette" });
  await dialog.getByRole("textbox").fill("Ligatures");
  await dialog.getByText("Ligatures", { exact: true }).click();
  await expect(page.locator(".settings-page h2")).toHaveText("Appearance › Terminal");
  await expect(page.locator(".settings-flash")).toContainText("Ligatures");
});

test("on a narrow screen a strip under the page switches pages and search covers the page", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 760 });
  await page.goto(process.env.SLOPWORLD_E2E_URL!);
  await expect(page.locator(".status")).toHaveText("connected");
  const openFromPalette = async (item: string) => {
    await page.locator(".bottom-bar").getByRole("button", { name: "Command palette" }).click();
    const dialog = page.getByRole("dialog", { name: "Command palette" });
    await dialog
      .locator(".palette-item")
      .filter({ hasText: new RegExp(`^${item}`) })
      .click();
  };
  const nav = page.getByRole("navigation", { name: "Settings pages" });
  const chip = (name: string) => nav.getByRole("button", { name, exact: true });
  const body = page.locator(".settings-page");

  await openFromPalette("Settings");
  await expect(body.locator("h2")).toHaveText("Appearance › Interface");
  // How many chips fit depends on the machine's fonts; the third may be cut off.
  for (const name of ["Interface", "Workspace"]) await expect(chip(name)).toBeInViewport({ ratio: 1 });
  await expect(chip("Terminal")).toBeInViewport();
  // A category only repeats its first page.
  await expect(chip("Appearance")).toBeHidden();
  const strip = (await page.locator(".settings-pages").boundingBox())!;
  const shown = (await body.boundingBox())!;
  expect(strip.y).toBeGreaterThanOrEqual(shown.y + shown.height - 1);

  await chip("Terminal").click();
  await expect(body.locator("h2")).toHaveText("Appearance › Terminal");
  await expect(chip("Terminal")).toHaveAttribute("aria-current", "page");

  // A picked result puts the results away and lands on its row.
  const search = page.getByRole("searchbox", { name: "Search settings" });
  await search.fill("time zone");
  await expect(body).toBeHidden();
  await nav.getByRole("option").first().click();
  await expect(search).toHaveValue("");
  await expect(page.locator(".settings-flash")).toBeInViewport();
  await expect(chip("General")).toBeInViewport({ ratio: 1 });

  // A link to a page far along the strip brings its chip into view.
  await openFromPalette("Usage");
  await expect(body.locator("h2")).toHaveText("Integrations › Usage");
  await expect(chip("Usage")).toBeInViewport({ ratio: 1 });
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(390);
});
