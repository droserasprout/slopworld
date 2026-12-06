import { expect, keepSharedPreferences, test } from "./fixtures";

test("Settings changes reach a second device while the layout and sidebar stay local", async ({ browser, page }) => {
  const url = process.env.SLOPWORLD_E2E_URL!;
  const second = await browser.newContext();
  await page.goto(url);
  await expect(page.locator(".status")).toHaveText("connected");
  // The theme and color mode are shared with every later spec.
  const restore = await keepSharedPreferences(page);
  try {
    const other = await second.newPage();
    await other.goto(url);
    await expect(other.locator(".status")).toHaveText("connected");

    await page.getByRole("button", { name: "Settings", exact: true }).click();

    // SlopWorld Calm is the default and always dark; color mode switches the
    // built-in SlopWorld palette.
    await expect(other.locator("html")).toHaveAttribute("data-theme", "dark");
    await page.getByRole("button", { name: "UI theme", exact: true }).click();
    await page.getByRole("menuitemcheckbox", { name: "SlopWorld", exact: true }).click();
    await page.getByRole("button", { name: "Color mode", exact: true }).click();
    await page.getByRole("menuitemcheckbox", { name: "Light" }).click();
    await expect(other.locator("html")).toHaveAttribute("data-theme", "light");

    await page.getByRole("button", { name: "Workspace", exact: true }).click();
    const sidebar = page.locator("aside.sidebar");
    const handle = sidebar.getByRole("separator", { name: "Resize sidebar", exact: true });
    const edge = (await handle.boundingBox())!;
    const original = (await sidebar.boundingBox())!.width;
    await page.mouse.move(edge.x + edge.width / 2, edge.y + edge.height / 2);
    await page.mouse.down();
    await page.mouse.move(edge.x + edge.width / 2 + 40, edge.y + edge.height / 2);
    await page.mouse.up();
    await expect.poll(async () => (await sidebar.boundingBox())?.width).toBe(original + 40);
    await expect.poll(async () => (await other.locator("aside.sidebar").boundingBox())?.width).toBe(original);
    await page.getByRole("checkbox", { name: "Show sidebar", exact: true }).uncheck();
    await expect(page.locator("aside.sidebar")).toHaveCount(0);
    await expect(other.locator("aside.sidebar")).toBeVisible();

    await page.getByRole("button", { name: "Interface", exact: true }).click();
    await page.getByRole("button", { name: "Reset Color mode to default", exact: true }).click();
    await expect(other.locator("html")).toHaveAttribute("data-theme", "dark");
  } finally {
    await restore();
    await second.close();
  }
});

test("Display's Fullscreen drives browser fullscreen and Escape stays with the page", async ({ page }) => {
  await page.goto(process.env.SLOPWORLD_E2E_URL!);
  await expect(page.locator(".status")).toHaveText("connected");
  await page.keyboard.press("Control+`");
  const palette = page.getByRole("dialog", { name: "Command palette" });
  await palette.getByRole("textbox").fill("Settings: Display");
  await palette.getByText("Settings: Display", { exact: true }).click();
  await expect(page.getByRole("checkbox", { name: "Inhibit screensaver" })).toBeDisabled();
  const fullscreen = page.getByRole("checkbox", { name: "Fullscreen" });
  await fullscreen.click();
  await expect.poll(() => page.evaluate(() => !!document.fullscreenElement)).toBe(true);
  // Chromium's Keyboard Lock keeps a short Escape press for the page.
  await page.keyboard.press("Escape");
  await expect(fullscreen).toBeChecked();
  await fullscreen.click();
  await expect.poll(() => page.evaluate(() => !!document.fullscreenElement)).toBe(false);
});

test("a second press on the top bar's Jukebox or Settings button closes what the first opened", async ({ page }) => {
  await page.goto(process.env.SLOPWORLD_E2E_URL!);
  await expect(page.locator(".status")).toHaveText("connected");
  const jukebox = page.locator(".topbar").getByRole("button", { name: "Jukebox", exact: true });
  await jukebox.click();
  await expect(page.getByRole("menu")).toBeVisible();
  await jukebox.click();
  await expect(page.getByRole("menu")).toBeHidden();

  const settings = page.locator(".topbar").getByRole("button", { name: "Settings", exact: true });
  const colorMode = page.getByRole("button", { name: "Color mode", exact: true });
  await settings.click();
  await expect(colorMode).toBeVisible();
  await settings.click();
  await expect(colorMode).toBeHidden();
});
