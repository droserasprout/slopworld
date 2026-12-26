import { mkdir, readFile, rm, unlink, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import type { Route } from "@playwright/test";
import { ProjectSchema } from "../src/protocol/gen/slopworld_pb";
import { allFiles, codeColumn, openAllFiles, openCheckout } from "./codeScreen";
import { cleaned, expect, openClient, type Page, PROTOBUF, protobuf, runPaletteCommand, test } from "./fixtures";

// The native Markdown and image readers, and CodeMirror code panes.

test.beforeEach(async ({ page }) => {
  await openClient(page);
});

async function openDoc(page: Page, name: string) {
  const files = await openAllFiles(page);
  const folder = files.locator(".browse-row").filter({ hasText: /^docs/ }).first();
  if ((await folder.getAttribute("aria-expanded")) !== "true") await folder.click();
  await files.locator(".browse-row").filter({ hasText: name }).click();
  await expect(page.locator(".pane-host:not(.hidden) .reader-path")).toContainText(name);
}

const body = (page: Page) => page.locator(".pane-host:not(.hidden) .reader-body");

/** Two drawn frames: anything a finished read schedules has run. */
const settled = (page: Page) =>
  page.evaluate(
    () => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))),
  );

async function openEditable(page: Page) {
  const files = await openAllFiles(page);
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
  const row = codeColumn(page).locator(".open-file").filter({ hasText: "guide.md" });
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

test("an editor follows its file until it holds a draft, then says that the file changed", async ({ page }) => {
  const file = process.env.SLOPWORLD_E2E_EDIT_FILE!;
  const original = await readFile(file, "utf8");
  const baseline = page.waitForResponse((response) => new URL(response.url()).pathname === "/api/files/stat");
  const { pane, editor } = await openEditable(page);
  const status = pane.locator(".status-line.error");
  try {
    await (await baseline).finished();
    await writeFile(file, "from an agent\n");
    await expect(editor).toContainText("from an agent", { timeout: 60_000 });

    // Saving reports a change too: no notice, and the undo history stays.
    await editor.click();
    await page.keyboard.press("Control+End");
    await page.keyboard.type("mine");
    // The read that the save's own change report causes.
    const reread = page.waitForResponse(
      async (response) => new URL(response.url()).pathname === "/api/read" && (await response.text()).includes("mine"),
      { timeout: 60_000 },
    );
    await page.keyboard.press("Control+s");
    await expect.poll(() => readFile(file, "utf8")).toBe("from an agent\nmine");
    await expect(pane.getByRole("button", { name: "Save" })).toBeDisabled();
    await reread;
    await settled(page);
    await expect(status).toHaveCount(0);
    await page.keyboard.press("Control+z");
    await expect(editor).not.toContainText("mine");

    await writeFile(file, "from another agent\n");
    await expect(status).toContainText("changed on disk", { timeout: 60_000 });
    await expect(editor).toContainText("from an agent");
    await pane.getByRole("button", { name: "Reload" }).click();
    await page.getByRole("dialog").getByRole("button", { name: "Confirm" }).click();
    await expect(editor).toContainText("from another agent");
    await expect(status).toHaveCount(0);

    // Reload discards a draft over an unchanged file too.
    await editor.click();
    await page.keyboard.type("draft");
    await expect(editor).toContainText("draft");
    await pane.getByRole("button", { name: "Reload" }).click();
    await page.getByRole("dialog").getByRole("button", { name: "Confirm" }).click();
    await expect(editor).not.toContainText("draft");

    // Undoing a draft whose file changed takes the file's text.
    await editor.click();
    await page.keyboard.type("x");
    await writeFile(file, "newest\n");
    await expect(status).toContainText("changed on disk", { timeout: 60_000 });
    await page.keyboard.press("Control+z");
    await expect(editor).toContainText("newest");
    await expect(status).toHaveCount(0);
  } finally {
    await writeFile(file, original);
  }
});

/** Hold the next matching request's reply, after the daemon has done the work. */
async function holdReply(page: Page, url: string, method: string) {
  let release!: () => void;
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  let arrived!: () => void;
  const done = new Promise<void>((resolve) => {
    arrived = resolve;
  });
  let taken = false;
  const handler = async (route: Route) => {
    if (taken || route.request().method() !== method) return route.fallback();
    taken = true;
    const response = await route.fetch();
    arrived();
    await held;
    await route.fulfill({ response });
  };
  await page.route(url, handler);
  return { done, release, stop: () => page.unroute(url, handler) };
}

test("typing, undo and saves that overlap a read of the file lose nothing", async ({ page }) => {
  const file = process.env.SLOPWORLD_E2E_EDIT_FILE!;
  const original = await readFile(file, "utf8");
  await writeFile(file, "base");
  const { pane, editor } = await openEditable(page);
  const status = pane.locator(".status-line.error");
  const unsaved = pane.getByText("Unsaved changes");
  try {
    await expect(editor).toHaveText("base");
    // Undone before the save is acknowledged, while the saved text is read back.
    await editor.click();
    await page.keyboard.press("Control+End");
    await page.keyboard.type("x");
    const save = await holdReply(page, "**/api/files/text", "PUT");
    const reread = page.waitForResponse(
      async (response) => new URL(response.url()).pathname === "/api/read" && (await response.text()).includes("basex"),
    );
    await page.keyboard.press("Control+s");
    await save.done;
    await page.keyboard.press("Control+z");
    await expect(editor).toHaveText("base");
    await reread;
    await settled(page);
    await expect(editor).toHaveText("base");
    save.release();
    await expect(unsaved).toBeVisible();
    await expect(editor).toHaveText("base");
    await expect(status).toHaveCount(0);
    await save.stop();
    await page.keyboard.press("Control+Shift+z");
    await expect(editor).toHaveText("basex");
    await expect(unsaved).toHaveCount(0);

    // Typed while a changed file is on its way to a clean editor.
    const read = await holdReply(page, "**/api/read?*", "GET");
    await writeFile(file, "theirs");
    await read.done;
    await page.keyboard.type("y");
    read.release();
    await expect(status).toContainText("File changed on disk");
    await expect(editor).toContainText("y");
    await read.stop();

    // A refused save's error goes when the file is as the draft left it.
    const compared = page.waitForResponse(
      async (response) =>
        new URL(response.url()).pathname === "/api/read" && (await response.text()).includes("theirs"),
    );
    await page.keyboard.press("Control+s");
    await compared;
    await settled(page);
    await expect(status).toContainText("File changed on disk");
    await writeFile(file, "basex");
    await expect(status).toHaveCount(0);
    await expect(unsaved).toBeVisible();
  } finally {
    await writeFile(file, original);
  }
});

test("an editor whose checkout is gone keeps its draft and says so", async ({ page }) => {
  const dir = join(dirname(dirname(process.env.SLOPWORLD_E2E_EDIT_FILE!)), "leaving");
  const projects = `${process.env.SLOPWORLD_E2E_URL!}/api/projects`;
  await mkdir(dir);
  await writeFile(join(dir, "leaving.txt"), "kept\n");
  try {
    const created = await page.request.post(projects, protobuf(ProjectSchema, { name: "Leaving", dir }));
    expect(created.ok(), await created.text()).toBe(true);
    await openAllFiles(page);
    await codeColumn(page).locator(".browse-heading").filter({ hasText: "Leaving" }).click();
    const files = codeColumn(page).getByRole("group", { name: "All files of Leaving" });
    await files.locator(".browse-row").filter({ hasText: "leaving.txt" }).click({ button: "right" });
    await page.getByRole("menuitem", { name: "Edit", exact: true }).click();
    const pane = page.locator(".pane-host:not(.hidden)");
    const editor = pane.locator(".cm-content");
    await expect(editor).toContainText("kept");
    await editor.click();
    await page.keyboard.type("draft ");
    await expect(pane.getByRole("button", { name: "Save" })).toBeEnabled();
    await cleaned(await page.request.delete(`${projects}/Leaving`, { headers: PROTOBUF }));
    await expect(pane.locator(".status-line.error")).toHaveText(
      "This checkout is no longer available. Copy your edits.",
    );
    await expect(pane.getByRole("button", { name: "Save" })).toBeDisabled();
    await expect(editor).toContainText("draft ");
  } finally {
    await cleaned(await page.request.delete(`${projects}/Leaving`, { headers: PROTOBUF }));
    await rm(dir, { recursive: true });
  }
});

test("a reader opened at a line stays where it was scrolled when its file changes", async ({ page }) => {
  const docs = join(dirname(process.env.SLOPWORLD_E2E_EDIT_FILE!), "docs");
  const file = join(docs, "long.md");
  const lines = (last: string) => `${Array.from({ length: 400 }, (_, i) => `line ${i + 1}`).join("\n")}\n${last}\n`;
  await writeFile(file, lines("before"));
  try {
    const baseline = page.waitForResponse((response) => new URL(response.url()).pathname === "/api/files/stat");
    await openDoc(page, "long.md");
    await (await baseline).finished();
    await page.locator(".pane-host:not(.hidden) .reader-toolbar").getByRole("button", { name: "View source" }).click();
    const field = page.locator(".pane-host:not(.hidden)").getByLabel("Jump to line");
    await field.fill(":300");
    await field.press("Enter");
    await expect(body(page).locator('[data-line="300"]')).toBeInViewport();
    await body(page).evaluate((element) => element.scrollTo(0, 0));
    await expect(body(page).locator('[data-line="1"]')).toBeInViewport();
    await writeFile(file, lines("after"));
    await expect(body(page).locator('[data-line="401"]')).toContainText("after", { timeout: 60_000 });
    await settled(page);
    await expect(body(page).locator('[data-line="1"]')).toBeInViewport();
  } finally {
    await unlink(file);
  }
});

test("following a link to a line again scrolls there again", async ({ page }) => {
  const docs = join(dirname(process.env.SLOPWORLD_E2E_EDIT_FILE!), "docs");
  const [long, index] = [join(docs, "target.md"), join(docs, "index.md")];
  await writeFile(long, Array.from({ length: 400 }, (_, i) => `line ${i + 1}`).join("\n"));
  await writeFile(index, "[there](target.md#L300)\n");
  try {
    // Kept open, so the link reuses its pane.
    await openDoc(page, "target.md");
    await codeColumn(page).locator(".open-file").filter({ hasText: "target.md" }).click({ button: "right" });
    await page.getByRole("menuitem", { name: "Keep open" }).click();
    for (let visit = 0; visit < 2; visit++) {
      await openDoc(page, "index.md");
      await body(page).getByRole("link", { name: "there" }).click();
      await expect(body(page).locator('[data-line="300"]')).toBeInViewport();
      await body(page).evaluate((element) => element.scrollTo(0, 0));
      await expect(body(page).locator('[data-line="1"]')).toBeInViewport();
    }
  } finally {
    await Promise.all([unlink(long), unlink(index)]);
  }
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
  // The first check sets the baseline; let it pass before the change.
  const baseline = page.waitForResponse((response) => new URL(response.url()).pathname === "/api/files/stat");
  await openDoc(page, "live.md");
  const doc = body(page).locator(".markdown-reader");
  await expect(doc.getByRole("heading", { name: "Live" })).toBeVisible();
  try {
    await (await baseline).finished();
    await writeFile(file, "# Changed\n");
    await expect(doc.getByRole("heading", { name: "Changed" })).toBeVisible({ timeout: 60_000 });
    await unlink(file);
    await expect(codeColumn(page).locator(".open-file").filter({ hasText: "live.md" })).toHaveCount(0, {
      timeout: 60_000,
    });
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
  const files = await openAllFiles(page);
  const row = files.locator(".browse-row").filter({ hasText: "editable.txt" });
  await row.click();
  const visible = page.locator(".pane-host:not(.hidden)");
  const editor = visible.locator(".cm-content");
  await expect(editor).toHaveAttribute("contenteditable", "false");
  // A reader names its file in its own header and its Open row.
  const title = visible.locator(".reader-path");
  await expect(title.locator(".topbar-name")).toHaveText("editable.txt");
  await expect(title.locator(".topbar-mark")).toHaveClass(/reader-view/);
  await expect(title).toHaveAttribute("title", /^editable\.txt\n.*\/editable\.txt\nE2E-Checkout · Main worktree$/);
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
    const code = await openCheckout(page);
    const changed = code
      .getByRole("tree", { name: "Checkouts" })
      .locator(".browse-row")
      .filter({ hasText: "editable.txt" })
      .first();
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
  const files = await openAllFiles(page);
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
  // Reading and laying out 8 MiB takes most of the default 5 s on a runner with few CPUs.
  const notice = visible.getByRole("status").filter({ hasText: "larger than 8 MiB" });
  await expect(notice).toBeVisible({ timeout: 60_000 });
  const editor = visible.locator(".cm-content");
  await expect(editor).toHaveAttribute("contenteditable", "false");
  // 8 MiB holds 83,886 whole 100-byte lines; the last one is whole.
  await editor.press("Control+End");
  await expect(visible.locator(".cm-activeLine")).toHaveText("");
  await expect(visible.locator(".cm-line").filter({ hasText: /^083886 x{92}$/ })).toBeVisible();
  // Edit cannot save a head over the whole file.
  const files = allFiles(page);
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
  let lastRead = Date.now();
  page.on("request", (request) => {
    const { pathname } = new URL(request.url());
    if (pathname === "/api/browse" || pathname === "/api/files/stat") {
      reads.push(pathname);
      lastRead = Date.now();
    }
  });
  await openDoc(page, "live.md");
  // The reader's first check arms its watch. Polling would read again every five seconds.
  await expect.poll(() => Date.now() - lastRead, { timeout: 60_000 }).toBeGreaterThan(8_000);
  reads.length = 0;
  const row = allFiles(page).locator(".browse-row").filter({ hasText: "added.md" });
  try {
    await writeFile(added, "# Added\n");
    await expect(row).toBeVisible();
  } finally {
    await unlink(added);
  }
  await expect(row).toHaveCount(0);
  expect(reads.length).toBeLessThanOrEqual(4);
});
