import { readFile, unlink, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { expect, type Page, runPaletteCommand, test } from "./fixtures";

// The native Markdown and image readers, and CodeMirror code panes.

test.beforeEach(async ({ page }) => {
  await page.goto(process.env.SLOPWORLD_E2E_URL!);
  await expect(page.locator(".status")).toHaveText("connected");
});

async function openDoc(page: Page, name: string) {
  if ((await page.getByRole("region", { name: "Files" }).count()) === 0) await page.keyboard.press("F2");
  const files = page.getByRole("region", { name: "Files" });
  const root = files.locator(".browse-heading").filter({ hasText: "E2E-Checkout" });
  if ((await root.getAttribute("aria-expanded")) !== "true") await root.click();
  const folder = files.locator(".browse-row").filter({ hasText: /^docs/ }).first();
  if ((await folder.getAttribute("aria-expanded")) !== "true") await folder.click();
  await files.locator(".browse-row").filter({ hasText: name }).click();
  await expect(page.locator(".pane-host:not(.hidden) .reader-path")).toContainText(name);
}

const body = (page: Page) => page.locator(".pane-host:not(.hidden) .reader-body");

async function openEditable(page: Page) {
  if (!(await page.getByRole("region", { name: "Files" }).count())) await page.keyboard.press("F2");
  const files = page.getByRole("region", { name: "Files" });
  const root = files.locator(".browse-heading").filter({ hasText: "E2E-Checkout" });
  if ((await root.getAttribute("aria-expanded")) !== "true") await root.click();
  await files.locator(".browse-row").filter({ hasText: "editable.txt" }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Edit", exact: true }).click();
  const pane = page.locator(".pane-host:not(.hidden)");
  const editor = pane.locator(".cm-content");
  await expect(editor).toHaveAttribute("contenteditable", "true");
  return { pane, editor };
}

test("Markdown renders GFM, keeps HTML safe, and loads only checkout images", async ({ page }) => {
  const web: string[] = [];
  await page.route("https://example.com/**", (route) => {
    web.push(route.request().url());
    return route.fulfill({ status: 404 });
  });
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
  await expect(doc.locator(".markdown-image-missing")).toHaveText(["remote badge", "missing badge"]);
  const addressed = await doc.evaluate((root) =>
    [...root.querySelectorAll("*")]
      .filter((node) => [...node.attributes].some((attribute) => /(^|:)href$|usemap/.test(attribute.name)))
      .map((node) => node.localName),
  );
  expect(addressed.every((name) => name === "a")).toBe(true);
  await expect(doc.locator("map, area, image, feImage, [fill], img[src]:not([src^='blob:'])")).toHaveCount(0);
  const before = page.url();
  await doc.getByText("SVG link").click();
  await doc.getByRole("img", { name: "mapped" }).click();
  await page.waitForTimeout(300);
  expect(page.url()).toBe(before);
  expect(web).toEqual([]);
  await expect(doc.locator("pre[data-lang=ts] code")).toHaveText("const x = 1;");
  const pixel = doc.getByRole("img", { name: "pixel" });
  await expect
    .poll(() => pixel.evaluate((image: HTMLImageElement) => (image.complete ? image.naturalWidth : 0)))
    .toBe(1);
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

  // The Open row ends with the reader's own controls.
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

test("an open reader follows its file: reloads on change and closes when it is gone", async ({ page }) => {
  const file = join(dirname(process.env.SLOPWORLD_E2E_EDIT_FILE!), "docs", "live.md");
  await openDoc(page, "live.md");
  const doc = body(page).locator(".markdown-reader");
  await expect(doc.getByRole("heading", { name: "Live" })).toBeVisible();
  try {
    // The first check sets the baseline; let it pass before the change.
    await page.waitForTimeout(6_000);
    await writeFile(file, "# Changed\n");
    await expect(doc.getByRole("heading", { name: "Changed" })).toBeVisible({ timeout: 15_000 });
    await unlink(file);
    await expect(page.getByRole("tree", { name: "Agents" }).getByRole("treeitem", { name: /live\.md/ })).toHaveCount(
      0,
      { timeout: 15_000 },
    );
  } finally {
    await writeFile(file, "# Live\n");
  }
});

test("a restored terminal pane whose session ended while away closes on connect", async ({ page }) => {
  type App = { workspace: { open(view: string, props: Record<string, string>): string; layout: { get(): unknown } } };
  const stale = "e2e-ended-terminal";
  const holds = () =>
    page.evaluate((name) => {
      const app = (window as unknown as { slopApp: App }).slopApp;
      return JSON.stringify(app.workspace.layout.get() ?? null).includes(name);
    }, stale);
  // A terminal pane saved in the layout, whose session the daemon no longer lists.
  await page.evaluate((name) => {
    (window as unknown as { slopApp: App }).slopApp.workspace.open("terminal", { session: name });
  }, stale);
  expect(await holds()).toBe(true);
  await page.reload();
  await expect(page.locator(".status")).toHaveText("connected");
  await expect.poll(holds).toBe(false);
});

test("a code pane views, diffs and saves edits only against the file the user read", async ({ page, pageErrors }) => {
  pageErrors.allow(/status of 400/);
  if (!(await page.getByRole("region", { name: "Files" }).count())) await page.keyboard.press("F2");
  const files = page.getByRole("region", { name: "Files" });
  const root = files.locator(".browse-heading").filter({ hasText: "E2E-Checkout" });
  if ((await root.getAttribute("aria-expanded")) !== "true") await root.click();
  const row = files.locator(".browse-row").filter({ hasText: "editable.txt" });
  await row.click();
  const visible = page.locator(".pane-host:not(.hidden)");
  const editor = visible.locator(".cm-content");
  await expect(editor).toHaveAttribute("contenteditable", "false");
  // A reader names its file in the top bar and its Open row.
  await expect(page.locator(".topbar-context .topbar-name")).toHaveText("editable.txt");
  await expect(page.locator(".topbar-context .topbar-mark")).toHaveClass(/reader-view/);
  await expect(page.locator(".topbar-context")).toHaveAttribute(
    "title",
    /^editable\.txt\n.*\/editable\.txt\nE2E-Checkout · Main worktree$/,
  );
  await row.click({ button: "right" });
  await page.getByRole("menuitem", { name: "Edit", exact: true }).click();
  await expect(editor).toHaveAttribute("contenteditable", "true");
  const file = process.env.SLOPWORLD_E2E_EDIT_FILE!;
  const original = await readFile(file, "utf8");
  try {
    await editor.press("Control+a");
    await page.keyboard.insertText("saved draft");
    await visible.getByRole("button", { name: "Save", exact: true }).click();
    await expect.poll(() => readFile(file, "utf8")).toBe("saved draft");
    await expect(visible.getByText("Unsaved changes")).toHaveCount(0);

    // Closing an editor with unsaved changes asks first; Cancel keeps the draft.
    await editor.press("Control+a");
    await page.keyboard.insertText("new draft");
    await runPaletteCommand(page, "Pane: Close pane");
    const confirm = page.getByRole("dialog", { name: "Confirm" });
    await expect(confirm).toContainText("discard unsaved changes");
    await confirm.getByRole("button", { name: "Cancel" }).click();
    await expect(editor).toHaveText("new draft");

    await writeFile(file, "agent edit");
    await editor.press("Control+s");
    await expect(visible).toContainText("File changed on disk");
    await expect(editor).toHaveText("new draft");
    expect(await readFile(file, "utf8")).toBe("agent edit");
    await page.keyboard.press("F3");
    const git = page.getByRole("region", { name: "Git" });
    const heading = git.locator(".browse-heading").filter({ hasText: "E2E-Checkout" }).first();
    if ((await heading.getAttribute("aria-expanded")) !== "true") await heading.click();
    const changed = git.locator(".browse-row").filter({ hasText: "editable.txt" }).first();
    await changed.click();
    await expect(editor).toContainText("+agent edit");
    await expect(editor).toHaveAttribute("contenteditable", "false");
  } finally {
    await writeFile(file, original);
  }
});

test("a failed reload keeps edits typed while the request was in flight", async ({ page }) => {
  const { pane, editor } = await openEditable(page);
  const file = process.env.SLOPWORLD_E2E_EDIT_FILE!;
  const original = await readFile(file, "utf8");
  let releaseRead!: () => void;
  const held = new Promise<void>((resolve) => {
    releaseRead = resolve;
  });
  const read = "**/api/read?*";
  await page.route(
    read,
    async (route) => {
      await held;
      await route.fulfill({ status: 503 });
    },
    { times: 1 },
  );
  try {
    await Promise.all([page.waitForRequest(read), pane.getByRole("button", { name: "Reload" }).click()]);
    await editor.press("Control+a");
    await page.keyboard.insertText("draft typed during reload");
    releaseRead();
    await expect(pane.locator(".status-line")).toContainText("HTTP 503");
    await expect(editor).toHaveText("draft typed during reload");
    await pane.getByRole("button", { name: "Save", exact: true }).click();
    await expect.poll(() => readFile(file, "utf8")).toBe("draft typed during reload");
  } finally {
    releaseRead();
    await page.unroute(read);
    await writeFile(file, original);
  }
});

test("Cut keeps the document if writing to the clipboard fails", async ({ page }) => {
  const { editor } = await openEditable(page);
  const original = await editor.textContent();
  await page.evaluate(() => {
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: {
        writeText: async () => {
          throw new Error("Clipboard denied");
        },
      },
    });
  });
  await editor.press("Control+a");
  await editor.dispatchEvent("contextmenu");
  await page.getByRole("menuitem", { name: "Cut", exact: true }).click();
  await expect(page.getByText("Could not copy to the clipboard")).toBeVisible();
  await expect(editor).toHaveText(original ?? "");
});

test("a code pane has its own text menu and a legible search panel", async ({ page }) => {
  if (!(await page.getByRole("region", { name: "Files" }).count())) await page.keyboard.press("F2");
  const files = page.getByRole("region", { name: "Files" });
  const root = files.locator(".browse-heading").filter({ hasText: "E2E-Checkout" });
  if ((await root.getAttribute("aria-expanded")) !== "true") await root.click();
  await files.locator(".browse-row").filter({ hasText: "editable.txt" }).click();
  const visible = page.locator(".pane-host:not(.hidden)");
  const editor = visible.locator(".cm-content");
  await expect(editor).toHaveAttribute("contenteditable", "false");
  // A read-only pane still offers copying, which the browser would not.
  await editor.click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: "Copy", exact: true })).toBeDisabled();
  await expect(page.getByRole("menuitem", { name: "Paste", exact: true })).toHaveCount(0);
  await page.getByRole("menuitem", { name: "Select all", exact: true }).click();
  await editor.click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: "Copy", exact: true })).toBeEnabled();
  await page.getByRole("menuitem", { name: "Find", exact: true }).click();
  const field = visible.locator(".cm-panels .cm-textfield").first();
  await expect(field).toBeFocused();
  const colors = await field.evaluate((node) => {
    const style = getComputedStyle(node);
    return [style.color, style.backgroundColor];
  });
  expect(colors[0]).not.toBe(colors[1]);
  expect(colors[1]).not.toBe("rgb(255, 255, 255)");
});

test("a file over the read limit opens as its head, read-only", async ({ page }) => {
  await openDoc(page, "huge.log");
  const visible = page.locator(".pane-host:not(.hidden)");
  await expect(visible.getByRole("status").filter({ hasText: "larger than 8 MiB" })).toBeVisible();
  const editor = visible.locator(".cm-content");
  await expect(editor).toHaveAttribute("contenteditable", "false");
  // 8 MiB holds 83,886 whole 100-byte lines; the last one is whole.
  await editor.press("Control+End");
  await expect(visible.locator(".cm-activeLine")).toHaveText("");
  await expect(visible.locator(".cm-line").filter({ hasText: /^083886 x{92}$/ })).toBeVisible();
  // Edit cannot save a head over the whole file.
  const files = page.getByRole("region", { name: "Files" });
  await files.locator(".browse-row").filter({ hasText: "huge.log" }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Edit", exact: true }).click();
  await expect(visible.getByRole("status").filter({ hasText: "larger than 8 MiB" })).toBeVisible();
  await expect(editor).toHaveAttribute("contenteditable", "false");
  await expect(visible.getByRole("button", { name: "Save", exact: true })).toHaveCount(0);
});

test("Files and readers follow the disk without polling it", async ({ page }) => {
  const docs = join(dirname(process.env.SLOPWORLD_E2E_EDIT_FILE!), "docs");
  const added = join(docs, "added.md");
  const reads: string[] = [];
  page.on("request", (request) => {
    const { pathname } = new URL(request.url());
    if (pathname === "/api/browse" || pathname === "/api/files/stat") reads.push(pathname);
  });
  await openDoc(page, "live.md");
  // The reader's first check comes within five seconds and arms its watch.
  await page.waitForTimeout(8_000);
  reads.length = 0;
  await page.waitForTimeout(8_000);
  expect(reads).toEqual([]);
  const row = page.getByRole("region", { name: "Files" }).locator(".browse-row").filter({ hasText: "added.md" });
  try {
    await writeFile(added, "# Added\n");
    await expect(row).toBeVisible({ timeout: 2_000 });
  } finally {
    await unlink(added);
  }
  await expect(row).toHaveCount(0, { timeout: 4_000 });
  expect(reads.length).toBeLessThanOrEqual(4);
});
