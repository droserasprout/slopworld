import { mkdir, rm, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { allFiles } from "./codeScreen";
import { expect, openClient, type Page, runPaletteCommand, test } from "./fixtures";

const checkout = () => dirname(process.env.SLOPWORLD_E2E_EDIT_FILE!);

async function write(path: string, text: string) {
  const file = join(checkout(), path);
  await mkdir(dirname(file), { recursive: true });
  await writeFile(file, text);
}

async function openPalette(page: Page) {
  await page.keyboard.press("Control+Backquote");
  return page.getByRole("dialog", { name: "Command palette" });
}

test.beforeEach(async ({ page }) => {
  await write("palette-probe/needleFile.txt", "found by name");
  await write("palette-probe/needleData.zip", "");
  await write("palette-probe/built/needleIgnored.txt", "");
  await write("palette-probe/.gitignore", "built/\n");
  await openClient(page);
});

test.afterEach(async () => {
  await rm(join(checkout(), "palette-probe"), { recursive: true, force: true });
});

test("the palette finds a file by part of its name and opens it", async ({ page }) => {
  const dialog = await openPalette(page);
  await dialog.getByRole("textbox").fill("needle fi");
  const row = dialog.locator(".palette-item").filter({ hasText: "needleFile.txt" });
  await expect(row).toContainText("E2E-Checkout");
  await expect(row).toContainText("palette-probe");
  await expect(dialog.locator(".palette-group")).toHaveText("Files");
  await page.keyboard.press("Enter");
  await expect(dialog).toBeHidden();
  await expect(page.locator(".pane-host:not(.hidden) .cm-content")).toContainText("found by name");
});

test("Open File lists only files, without ignored ones", async ({ page }) => {
  await runPaletteCommand(page, "Files: Open File…");
  const dialog = page.getByRole("dialog", { name: "Command palette" });
  await expect(dialog.locator(".palette-prompt")).toHaveText("Files: Open File:");
  await expect(dialog.locator(".palette-empty")).toHaveText("Type part of a file name.");
  await dialog.getByRole("textbox").fill("needle");
  await expect(dialog.locator(".palette-title")).toHaveText(["needleData.zip", "needleFile.txt"]);
  await dialog.getByRole("textbox").fill("needle nothing like it");
  await expect(dialog.locator(".palette-empty")).toHaveText("No matches");

  // No reader takes an archive: Code shows it instead.
  await dialog.getByRole("textbox").fill("needleData");
  await dialog.getByText("needleData.zip").click();
  await expect(allFiles(page).getByText("needleData.zip")).toBeVisible();
});

test("a found file has the sidebar's hover buttons", async ({ page }) => {
  const dialog = await openPalette(page);
  await dialog.getByRole("textbox").fill("needle");
  const row = dialog.locator(".palette-item").filter({ hasText: "needleFile.txt" });
  const edit = row.getByRole("button", { name: "Open this file in an editor." });
  await expect(edit).toBeHidden();
  // The size alone: more results may still land above the row and move it.
  const size = async () => {
    const box = (await row.boundingBox())!;
    return [box.width, box.height];
  };
  const before = await size();
  await row.hover();
  await expect(edit).toBeVisible();
  await expect(row.getByRole("button", { name: "View this file." })).toBeVisible();
  expect(await size()).toEqual(before);

  // The button acts instead of the row, and the palette closes.
  await edit.click();
  await expect(dialog).toBeHidden();
  const editor = page.locator(".pane-host:not(.hidden) .cm-content");
  await expect(editor).toContainText("found by name");
  await expect(editor).toHaveAttribute("contenteditable", "true");

  // No reader takes an archive, so it has none.
  const again = await openPalette(page);
  await again.getByRole("textbox").fill("needleData");
  await again.locator(".palette-item").filter({ hasText: "needleData.zip" }).hover();
  await expect(again.locator(".palette-actions button")).toHaveCount(0);
});
