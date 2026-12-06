import { expect, test } from "./fixtures";

// Settings: Audio: sources, the shared-player
// options, and the daemon's radio output or why it has none.

test("the Audio page gates sources and radio output on what the daemon can play", async ({ page }) => {
  await page.goto(process.env.SLOPWORLD_E2E_URL!);
  await expect(page.locator(".status")).toHaveText("connected");
  // Capabilities may arrive after the status turns connected; read them once they have.
  await page.waitForFunction(
    () =>
      (
        window as unknown as { slopApp: { hub: { capabilities: { get(): unknown } } } }
      ).slopApp.hub.capabilities.get() != null,
  );
  // What the daemon reports, independent of how the page labels it.
  const { playback, spotifyAvailable } = await page.evaluate(() => {
    const app = (
      window as unknown as {
        slopApp: {
          hub: {
            capabilities: { get(): { audioPlayback?: boolean; ncspot?: boolean; librespot?: boolean } | null };
          };
          services: { jukebox: { output: { get(): string } } };
        };
      }
    ).slopApp;
    const capabilities = app.hub.capabilities.get();
    // The daemon host plays Spotify through ncspot, this device through librespot.
    const host = app.services.jukebox.output.get() === "host";
    return {
      playback: capabilities?.audioPlayback === true,
      spotifyAvailable: host ? capabilities?.ncspot === true : capabilities?.librespot === true,
    };
  });

  await page.keyboard.press("Control+Shift+p");
  const palette = page.getByRole("dialog", { name: "Command palette" });
  await palette.getByRole("textbox").fill("Settings: Audio");
  await palette.getByText("Settings: Audio", { exact: true }).click();
  const settings = page.locator(".settings-page");

  await expect(settings.getByText("Choose which sources appear in the jukebox.")).toBeVisible();
  // An unavailable source cannot be shown.
  const spotify = settings.getByRole("row").filter({ hasText: "Spotify" });
  const show = spotify.getByRole("checkbox", { name: "Show Spotify" });
  if (spotifyAvailable) {
    await expect(spotify).toContainText("Yes");
    await expect(show).toBeEnabled();
  } else {
    await expect(spotify).toContainText("Unavailable");
    await expect(show).toBeDisabled();
  }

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
