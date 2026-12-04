import { expect, test, type Page } from "@playwright/test";

// The native Markdown and image readers (mod `MarkdownPreview`, `ImagePreview`).

test.beforeEach(async ({ page }) => {
  page.on("pageerror", (error) => console.error(error));
  await page.goto(process.env.SLOPWORLD_E2E_URL!);
  await expect(page.locator(".status")).toHaveText("connected");
});

async function openDoc(page: Page, name: string) {
  if (await page.getByRole("region", { name: "Files" }).count() === 0) await page.keyboard.press("F2");
  const files = page.getByRole("region", { name: "Files" });
  const root = files.locator(".browse-heading").filter({ hasText: "E2E-Checkout" });
  if (await root.getAttribute("aria-expanded") !== "true") await root.click();
  const folder = files.locator(".browse-row").filter({ hasText: /^docs/ }).first();
  if (await folder.getAttribute("aria-expanded") !== "true") await folder.click();
  await files.locator(".browse-row").filter({ hasText: name }).click();
  await expect(page.locator(".pane-host:not(.hidden) .reader-path")).toContainText(name);
}

const body = (page: Page) => page.locator(".pane-host:not(.hidden) .reader-body");

test("Markdown renders GFM, keeps HTML safe, and loads checkout and web images", async ({ page }) => {
  // The web image is served here; one that fails keeps its alt text.
  await page.route("https://example.com/remote.png", (route) => route.fulfill({
    contentType: "image/png",
    body: Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==", "base64"),
  }));
  await page.route("https://example.com/missing.png", (route) => route.fulfill({ status: 404 }));
  await openDoc(page, "guide.md");
  const doc = body(page).locator(".markdown-reader");
  await expect(doc.getByRole("heading", { name: "Guide", level: 1 })).toHaveAttribute("id", "user-content-guide");
  const boxes = doc.getByRole("checkbox");
  await expect(boxes).toHaveCount(2);
  await expect(boxes.first()).toBeChecked();
  await expect(boxes.nth(1)).not.toBeChecked();
  await expect(doc.locator("li li")).toHaveText("nested item");
  await expect(doc.locator("th").first()).toHaveAttribute("align", "left");
  await expect(doc.locator("details summary")).toHaveText("More");
  await expect(doc.locator("script")).toHaveCount(0);
  expect(await page.evaluate(() => (window as { __pwned?: number }).__pwned)).toBeUndefined();
  const remote = doc.getByRole("img", { name: "remote badge" });
  await expect.poll(() => remote.evaluate((image: HTMLImageElement) => image.complete ? image.naturalWidth : 0)).toBe(1);
  expect(await remote.getAttribute("referrerpolicy")).toBe("no-referrer");
  await expect(doc.locator(".markdown-image-missing")).toHaveText("missing badge");
  await expect(doc.locator("pre[data-lang=ts] code")).toHaveText("const x = 1;");
  const pixel = doc.getByRole("img", { name: "pixel" });
  await expect.poll(() => pixel.evaluate((image: HTMLImageElement) => image.complete ? image.naturalWidth : 0)).toBe(1);
  expect(await pixel.getAttribute("src")).toMatch(/^blob:/);

  // The text menu copies the selection and a link's address.
  await page.evaluate(() => {
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText: async (text: string) => sessionStorage.setItem("reader-copy", text) },
    });
  });
  await doc.locator("th").first().click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: "Copy" })).toBeDisabled();
  await page.getByRole("menuitem", { name: "Select all" }).click();
  // Closing the menu writes preferences; the document must not rebuild under the selection.
  await page.waitForTimeout(300);
  await doc.locator("th").first().click({ button: "right" });
  await page.getByRole("menuitem", { name: "Copy" }).click();
  await expect.poll(() => page.evaluate(() => sessionStorage.getItem("reader-copy"))).toContain("nested item");
  await doc.getByRole("link", { name: "Notes" }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Copy link address" }).click();
  await expect.poll(() => page.evaluate(() => sessionStorage.getItem("reader-copy"))).toMatch(/notes\.md$/);

  await page.locator(".pane-host:not(.hidden) .reader-toolbar").getByRole("button", { name: "View source" }).click();
  const source = body(page).locator(".reader-source");
  await source.click({ button: "right" });
  await page.getByRole("menuitem", { name: "Select all" }).click();
  await page.waitForTimeout(300);
  await source.click({ button: "right" });
  await page.getByRole("menuitem", { name: "Copy" }).click();
  await expect.poll(() => page.evaluate(() => sessionStorage.getItem("reader-copy"))).toContain("- [x]");
  await page.locator(".pane-host:not(.hidden) .reader-toolbar").getByRole("button", { name: "Preview" }).click();

  // The Open row ends with the reader's own controls (mod `Sidebar.OpenFileMenu`).
  const row = page.getByRole("tree", { name: "Agents" }).getByRole("treeitem", { name: /guide\.md/ });
  await row.click({ button: "right" });
  await expect(page.getByRole("menuitem").last()).toHaveText("Close");
  await expect(page.getByRole("menuitem").nth(-2)).toHaveText("Keep open");
  await page.getByRole("menuitem", { name: "Keep open" }).click();
  await row.click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: "Keep open" })).toHaveCount(0);
  await page.keyboard.press("Escape");

  await doc.getByRole("link", { name: "Notes" }).click();
  await expect(page.locator(".pane-host:not(.hidden) .reader-path")).toContainText("notes.md");
});

test("the image reader fits, shows its size, and toggles to 100%", async ({ page }) => {
  await openDoc(page, "shape.svg");
  const toolbar = page.locator(".pane-host:not(.hidden) .reader-toolbar");
  await expect(toolbar.locator(".reader-dimensions")).toHaveText("40 × 20");
  await toolbar.getByRole("button", { name: "100%" }).click();
  await expect(toolbar.getByRole("button", { name: "Fit" })).toBeVisible();
  await expect(body(page).locator(".reader-image-frame.actual")).toBeVisible();
  await body(page).getByRole("img", { name: "shape.svg" }).click();
  await expect(toolbar.getByRole("button", { name: "100%" })).toBeVisible();

  await openDoc(page, "pixel.png");
  await expect(toolbar.locator(".reader-dimensions")).toHaveText("1 × 1");
});
