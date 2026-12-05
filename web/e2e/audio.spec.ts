import { expect, test } from "@playwright/test";

// Settings: Audio: sources, the shared-player
// options, and the daemon's radio output or why it has none.

test("the Audio page gates sources and radio output on what the daemon can play", async ({ page }) => {
  await page.goto(process.env.SLOPWORLD_E2E_URL!);
  await expect(page.locator(".status")).toHaveText("connected");
  const playback = await page.evaluate(
    () =>
      (
        window as unknown as {
          slopApp: { hub: { capabilities: { get(): { audioPlayback?: boolean } | null } } };
        }
      ).slopApp.hub.capabilities.get()?.audioPlayback === true,
  );

  await page.keyboard.press("Control+Shift+p");
  const palette = page.getByRole("dialog", { name: "Command palette" });
  await palette.getByRole("textbox").fill("Settings: Audio");
  await palette.getByText("Settings: Audio", { exact: true }).click();
  const settings = page.locator(".settings-page");

  await expect(settings.getByText("Choose which sources appear in the jukebox.")).toBeVisible();
  // An unavailable source cannot be shown.
  const spotify = settings.getByRole("row").filter({ hasText: "Spotify" });
  const show = spotify.getByRole("checkbox", { name: "Show Spotify" });
  if (await spotify.getByText("Unavailable").count()) await expect(show).toBeDisabled();
  else await expect(show).toBeEnabled();

  // The shared player outlives this client; its Stop on exit is offered for it only.
  await expect(settings.getByRole("checkbox", { name: "Stop on exit" })).toBeVisible();

  if (playback) {
    await expect(settings.getByRole("button", { name: "Audio system", exact: true })).toHaveText(/^Auto/);
    await expect(settings.getByRole("button", { name: "Refresh devices" })).toBeVisible();
  } else {
    await expect(settings.getByText("This server has no audio output.")).toBeVisible();
    await expect(settings.getByRole("button", { name: "Refresh devices" })).toHaveCount(0);
  }
});
