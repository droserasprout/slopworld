import { fromBinary } from "@bufbuild/protobuf";
import { ConfigResultSchema, PresetsReplySchema } from "../src/protocol/gen/slopworld_pb";
import { cleaned, expect, keepSharedPreferences, openClient, PROTOBUF, test } from "./fixtures";

test("Settings changes reach a second device while the layout and sidebar stay local", async ({ browser, page }) => {
  const second = await browser.newContext({ colorScheme: "dark" });
  await openClient(page);
  const restore = await keepSharedPreferences(page);
  try {
    const other = await second.newPage();
    await openClient(other);

    await page.getByRole("button", { name: "Settings", exact: true }).click();

    // Color mode picks the dark or the light theme; each slot has its own choice. The
    // defaults are SlopWorld Moss and Adwaita Light, and System follows the pinned dark.
    const background = () => other.locator("html").evaluate((root) => root.style.getPropertyValue("--bg"));
    await expect(other.locator("html")).toHaveAttribute("data-theme", "dark");
    await expect.poll(background).toBe("#1e1f15");
    await page.getByRole("button", { name: "Color mode", exact: true }).click();
    await page.getByRole("menuitemcheckbox", { name: "Light" }).click();
    await expect(other.locator("html")).toHaveAttribute("data-theme", "light");
    await expect.poll(background).toBe("#ffffff");
    await page.getByRole("button", { name: "Light theme", exact: true }).click();
    await page.getByRole("menuitemcheckbox", { name: "Solarized Light", exact: true }).click();
    await expect.poll(background).toBe("#fdf6e3");
    await page.getByRole("button", { name: "Reset Light theme to default", exact: true }).click();
    await expect.poll(background).toBe("#ffffff");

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
  await openClient(page);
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
  await openClient(page);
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

test("Instructions stores an edited rule, switches one off and resets to the built-in text", async ({ page }) => {
  const url = process.env.SLOPWORLD_E2E_URL!;
  const stored = async () =>
    fromBinary(ConfigResultSchema, await (await page.request.get(`${url}/api/config`)).body()).values?.daemon
      ?.instructions;
  await openClient(page);
  await page.keyboard.press("Control+`");
  const palette = page.getByRole("dialog", { name: "Command palette" });
  await palette.getByRole("textbox").fill("Settings: Instructions");
  await palette.getByText(/^Settings: .*Instructions$/).click();
  const text = page.getByRole("textbox", { name: "Board: text" });
  const include = page.getByRole("checkbox", { name: "Delegation: include in the briefing" });
  const save = page.getByRole("button", { name: "Save", exact: true });
  await expect(text).toHaveValue(/^Under `slopctl board`: find cards with `show --search TEXT`/);
  const builtin = await text.inputValue();

  await text.fill("x".repeat(1201));
  await expect(page.getByText("1201 characters; at most 1200 are allowed.")).toBeVisible();
  await expect(save).toBeDisabled();
  await text.fill("Keep cards short.");
  await include.uncheck();
  await expect(page.getByText("Unsaved changes", { exact: true })).toBeVisible();
  await save.click();
  await expect(page.getByText("Saved.", { exact: true })).toBeVisible();
  await expect.poll(async () => (await stored())?.board?.text).toBe("Keep cards short.");
  expect(await stored()).toMatchObject({ delegation: { enabled: false } });

  await page.getByRole("button", { name: "Reset Board: text to default" }).click();
  await expect(text).toHaveValue(builtin);
  await include.check();
  await save.click();
  await expect.poll(async () => (await stored())?.board?.text).toBe("");
  await expect(text).toHaveValue(builtin);
  expect(await stored()).toMatchObject({ delegation: { enabled: true, text: "" } });
});

test("a sandbox switch ticked and unticked again leaves nothing to save", async ({ page }) => {
  await openClient(page);
  await page.keyboard.press("Control+`");
  const palette = page.getByRole("dialog", { name: "Command palette" });
  await palette.getByRole("textbox").fill("Settings: Sandbox");
  await palette.getByText(/^Settings: .*Sandbox$/).click();
  const audio = page.getByRole("checkbox", { name: "Audio", exact: true });
  const unsaved = page.getByText("Unsaved changes", { exact: true });
  await expect(audio).not.toBeChecked();
  await audio.check();
  await expect(unsaved).toBeVisible();
  await audio.uncheck();
  await expect(unsaved).toBeHidden();
  await expect(page.getByRole("button", { name: "Save", exact: true })).toBeDisabled();
});

test("disabling an app feature removes its tuning from the launch command line", async ({ page, request }) => {
  const url = process.env.SLOPWORLD_E2E_URL!;
  const preset = `${url}/api/presets/app_presets/codex`;
  const headers = PROTOBUF;
  const launch = async () => {
    const reply = await request.get(`${url}/api/presets`);
    return fromBinary(PresetsReplySchema, await reply.body()).commands.find(({ name }) => name === "codex")?.launchCmd;
  };
  await openClient(page);
  // The presets arrive late: their menu must not open empty before that.
  let deliver!: () => void;
  const delivered = new Promise<void>((resolve) => {
    deliver = resolve;
  });
  await page.route("**/api/presets", async (route) => {
    await delivered;
    await route.continue();
  });
  try {
    expect(await launch()).toContain("--yolo");
    await page.keyboard.press("Control+Backquote");
    const palette = page.getByRole("dialog", { name: "Command palette" });
    await palette.getByRole("textbox").fill("Settings: Apps");
    await palette.getByText(/^Settings: .*Apps$/).click();
    const system = page.getByRole("button", { name: "System presets", exact: true });
    await expect(system).toBeDisabled();
    deliver();
    await system.click();
    await page.getByRole("menuitemcheckbox", { name: "codex", exact: true }).click();
    // A system app shows its features read-only until it is copied.
    await expect(page.getByRole("checkbox", { name: /^auto-approve/ })).toBeDisabled();
    await page.getByRole("button", { name: "Copy to user", exact: true }).click();
    await page.getByRole("dialog").getByRole("button", { name: "Save", exact: true }).click();
    const toggle = page.getByRole("checkbox", { name: "auto-approve", exact: true });
    await expect(toggle).toBeChecked();
    await toggle.uncheck();
    await page.getByRole("button", { name: "Save", exact: true }).click();
    await expect.poll(launch).not.toContain("--yolo");
    expect(await launch()).toContain("tui.fullscreen_transcript=false");
  } finally {
    await cleaned(await request.delete(preset, { headers }));
  }
});
