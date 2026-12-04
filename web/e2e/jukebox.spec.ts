import { expect, test } from "@playwright/test";

test("station presets update the jukebox catalog in another client", async ({ page, context }) => {
  const url = process.env.SLOPWORLD_E2E_URL!;
  const second = await context.newPage();
  for (const client of [page, second]) {
    await client.goto(url);
    await expect(client.locator(".status")).toHaveText("connected");
    // The top-bar ♫ button is the playback menu; the station view opens from the palette.
    await client.keyboard.press("Control+Shift+p");
    const palette = client.getByRole("dialog", { name: "Command palette" }).getByRole("textbox");
    await palette.fill("Open jukebox");
    await palette.press("Enter");
    await expect(client.getByRole("region", { name: "Radio stations" })).toBeVisible();
  }

  const id = "e2e-jukebox";
  const name = "E2E Test Station";
  try {
    await page.getByRole("button", { name: "Add station" }).click();
    const editor = page.getByRole("dialog", { name: "Add station" });
    await editor.getByLabel("Station ID").fill(id);
    await editor.getByLabel("Name", { exact: true }).fill(name);
    await editor.getByLabel("Stream URL").fill("http://127.0.0.1:1/radio");
    await editor.getByLabel("Bitrate (kbps)", { exact: true }).fill("128");
    await editor.getByRole("button", { name: "Save station" }).click();
    await expect(editor).toBeHidden();

    await expect(second.getByRole("heading", { name })).toBeVisible();
    await expect(second.getByRole("button", { name: "128 kbps" })).toBeVisible();

    await page.getByTitle(`Remove ${name}`).click();
    const remove = page.getByRole("dialog", { name: "Remove station" });
    await remove.getByRole("button", { name: "Remove station" }).click();
    await expect(second.getByRole("heading", { name })).toBeHidden();
  } finally {
    await page.request.delete(`${url}/api/jukebox/presets/${id}`);
    await second.close();
  }
});
