import { expect, test } from "@playwright/test";

test("Settings changes reach a second device while the layout and sidebar stay local", async ({ browser, page }) => {
  const url = process.env.SLOPWORLD_E2E_URL!;
  const second = await browser.newContext();
  try {
    await page.goto(url);
    const other = await second.newPage();
    await other.goto(url);
    await expect(page.locator(".status")).toHaveText("connected");
    await expect(other.locator(".status")).toHaveText("connected");

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    const upload = page.getByLabel("Upload settings file");
    await expect(upload).toBeVisible();
    await upload.setInputFiles({
      name: "SlopWorld.toml", mimeType: "text/plain", buffer: Buffer.from("fontSize = 14\n"),
    });
    await expect(upload).toHaveCount(0);

    await page.getByLabel("Color mode").selectOption("light");
    await expect(other.locator("html")).toHaveAttribute("data-theme", "light");

    await page.getByRole("button", { name: "Sidebar and status bar" }).click();
    await page.getByRole("checkbox", { name: "Show sidebar", exact: true }).uncheck();
    await expect(page.locator("aside.sidebar")).toHaveCount(0);
    await expect(other.locator("aside.sidebar")).toBeVisible();

    await page.getByRole("button", { name: "Appearance", exact: true }).click();
    await page.getByLabel("Color mode").selectOption("dark");
    await expect(other.locator("html")).toHaveAttribute("data-theme", "dark");
  } finally {
    await second.close();
  }
});
