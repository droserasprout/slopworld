import { expect, type Locator, type Page } from "./fixtures";

export const codeColumn = (page: Page) => page.getByRole("complementary", { name: "Code" });

/** The Code screen's column, opened with F2 when it is not on show. */
export async function openCode(page: Page): Promise<Locator> {
  const code = codeColumn(page);
  if (!(await code.isVisible())) await page.keyboard.press("F2");
  await expect(code).toBeVisible();
  return code;
}

/** Every checkout heading's own row, unfolded: the changes, then All files. */
export async function openCheckout(page: Page): Promise<Locator> {
  const code = await openCode(page);
  const root = code.locator(".browse-heading").filter({ hasText: "E2E-Checkout" });
  await expect(root).toBeVisible();
  if ((await root.getAttribute("aria-expanded")) !== "true") await root.click();
  return code;
}

/** The fixture checkout's own files, unfolded. */
export async function openAllFiles(page: Page): Promise<Locator> {
  const code = await openCheckout(page);
  // The rows are siblings, and other projects have an All files of their own.
  const all = code
    .locator('.browse-heading:has-text("E2E-Checkout") ~ [role="treeitem"]')
    .filter({ has: page.getByText("All files", { exact: true }) })
    .first();
  await expect(all).toBeVisible();
  if ((await all.getAttribute("aria-expanded")) !== "true") await all.click();
  const files = allFiles(page);
  await expect(files).toBeVisible();
  return files;
}

export const allFiles = (page: Page) => codeColumn(page).getByRole("group", { name: /^All files of / });

/** Open `notes.md` from the fixture checkout's files, as a preview. */
export async function openNotes(page: Page): Promise<void> {
  const files = await openAllFiles(page);
  await files.locator(".browse-row").filter({ hasText: "notes.md" }).click();
}
