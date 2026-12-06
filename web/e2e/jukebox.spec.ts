import { create, toBinary } from "@bufbuild/protobuf";
import { JukeboxLikeSchema } from "../src/protocol/gen/slopworld_pb";
import { cleaned, expect, test } from "./fixtures";

test("station presets update the jukebox catalog in another client", async ({ page, context }) => {
  const url = process.env.SLOPWORLD_E2E_URL!;
  const second = await context.newPage();
  for (const client of [page, second]) {
    await client.goto(url);
    await expect(client.locator(".status")).toHaveText("connected");
    // The top-bar ♫ button is the playback menu; the station view opens from the palette.
    await client.keyboard.press("Control+Shift+p");
    const palette = client.getByRole("dialog", { name: "Command palette" }).getByRole("textbox");
    // The full label: with ncspot on the host, fuzzy "Open jukebox" ranks "Jukebox: Open Spotify Player" first.
    await palette.fill("Workspace: Open jukebox");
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
    await cleaned(await page.request.delete(`${url}/api/jukebox/presets/${id}`));
    await second.close();
  }
});

test("History lists the daemon's likes, copies a field and edits the document", async ({ page }) => {
  const url = process.env.SLOPWORLD_E2E_URL!;
  const liked = await page.request.post(`${url}/api/jukebox/likes`, {
    headers: { "content-type": "application/x-protobuf" },
    data: Buffer.from(
      toBinary(
        JukeboxLikeSchema,
        create(JukeboxLikeSchema, {
          at: "2026-12-04T10:00:00Z",
          source: "E2E Radio",
          artist: "E2E Artist",
          title: "E2E Song",
          originalTitle: "E2E ARTIST - E2E SONG (radio edit)",
        }),
      ),
    ),
  });
  expect(liked.ok(), await liked.text()).toBe(true);
  await page.goto(url);
  await expect(page.locator(".status")).toHaveText("connected");
  await page.keyboard.press("Control+Shift+p");
  const palette = page.getByRole("dialog", { name: "Command palette" }).getByRole("textbox");
  await palette.fill("Jukebox: History");
  await palette.press("Enter");

  const history = page.getByRole("dialog", { name: "Jukebox history" });
  const row = history.getByRole("row").filter({ hasText: "E2E Song" });
  await expect(row).toContainText("E2E Radio");
  await row.click();
  const details = history.getByRole("region", { name: "Like details" });
  await expect(details).toContainText("E2E ARTIST - E2E SONG (radio edit)");

  // Search filters the rows and closes the details of a like it hides.
  const search = history.getByRole("searchbox", { name: "Search liked songs" });
  await search.fill("no such song");
  await expect(history.getByText('No tracks match "no such song".')).toBeVisible();
  await expect(history.getByText(/^0 of \d+ tracks$/)).toBeVisible();
  await expect(details).toBeHidden();
  await search.fill("e2e radio");
  await expect(row).toBeVisible();
  await search.fill("");

  await history.getByRole("button", { name: "Edit file" }).click();
  const editor = page.getByRole("dialog", { name: "Edit liked songs" });
  const text = editor.getByRole("textbox", { name: "Liked songs" });
  await expect(text).toHaveValue(/title = "E2E Song"/);
  await text.fill((await text.inputValue()).replace('title = "E2E Song"', 'title = "E2E Renamed"'));
  await editor.getByRole("button", { name: "Save" }).click();
  await expect(editor).toBeHidden();
  await expect(history.getByRole("row").filter({ hasText: "E2E Renamed" })).toBeVisible();
});
