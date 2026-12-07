import { appendFile, readFile, unlink, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { ConfigPatchSchema, ConfigResultSchema } from "../src/protocol/gen/slopworld_pb";
import { expect, keepSharedPreferences, type Page, runPaletteCommand, test } from "./fixtures";

// The native Markdown and image readers.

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

test("a pager restarts on its changed file in the same pane", async ({ page }) => {
  if ((await page.getByRole("region", { name: "Files" }).count()) === 0) await page.keyboard.press("F2");
  const files = page.getByRole("region", { name: "Files" });
  const root = files.locator(".browse-heading").filter({ hasText: "E2E-Checkout" });
  if ((await root.getAttribute("aria-expanded")) !== "true") await root.click();
  await files.locator(".browse-row").filter({ hasText: "editable.txt" }).click();
  const pager = () =>
    page.evaluate(() => {
      type Pane = { id: string; view: string; props: Record<string, string> };
      type Node = { panes?: Pane[]; children?: Node[] };
      const app = (window as unknown as { slopApp: { workspace: { layout: { get(): Node | null } } } }).slopApp;
      const all: Pane[] = [];
      const walk = (node: Node | null) => {
        if (!node) return;
        all.push(...(node.panes ?? []));
        node.children?.forEach(walk);
      };
      walk(app.workspace.layout.get());
      const pane = all.find(
        (entry) => entry.view === "terminal" && entry.props.intent === "view" && entry.props.path === "editable.txt",
      );
      return pane ? `${pane.id} ${pane.props.session}` : "";
    });
  await expect.poll(pager, { timeout: 15_000 }).not.toBe("");
  const [paneId, session] = (await pager()).split(" ");
  const editFile = process.env.SLOPWORLD_E2E_EDIT_FILE!;
  const original = await readFile(editFile);
  const configUrl = `${process.env.SLOPWORLD_E2E_URL!}/api/config`;
  const pagerSetting = async () =>
    fromBinary(ConfigResultSchema, await (await page.request.get(configUrl)).body()).values?.commands?.pager ?? "";
  const savedPager = await pagerSetting();
  try {
    await page.waitForTimeout(6_000);
    await appendFile(editFile, "appended\n");
    await expect.poll(pager, { timeout: 15_000 }).not.toBe(`${paneId} ${session}`);
    expect((await pager()).split(" ")[0]).toBe(paneId);

    const refreshed = await pager();
    await page.keyboard.press("Control+`");
    const palette = page.getByRole("dialog", { name: "Command palette" });
    await palette.getByRole("textbox").fill("Settings: Appearance - Code");
    await palette.getByText("Settings: Appearance - Code", { exact: true }).click();
    await page.locator(".settings-page").getByRole("button", { name: "Pager", exact: true }).click();
    await page.getByRole("menuitemcheckbox", { name: /^less$/ }).click();
    await page.locator(".settings-page").getByRole("button", { name: "Save" }).click();
    const offer = page.getByRole("dialog", { name: "Apply reader settings" });
    await expect(offer).toContainText("Restart active pager and diff tabs");
    await offer.getByRole("button", { name: "Yes" }).click();
    await expect.poll(pager, { timeout: 15_000 }).not.toBe(refreshed);
    expect((await pager()).split(" ")[0]).toBe(paneId);
  } finally {
    await writeFile(editFile, original);
    const restored = await page.request.put(`${configUrl}/patch`, {
      headers: { "content-type": "application/x-protobuf" },
      data: Buffer.from(
        toBinary(
          ConfigPatchSchema,
          create(ConfigPatchSchema, { values: { commands: { pager: savedPager } }, paths: ["commands.pager"] }),
        ),
      ),
    });
    expect(restored.ok(), await restored.text()).toBe(true);
  }
  expect(await pagerSetting()).toBe(savedPager);
});

test("stepping sessions with Alt+X from a pager pane stops no session it passes", async ({ page }) => {
  if ((await page.getByRole("region", { name: "Files" }).count()) === 0) await page.keyboard.press("F2");
  const files = page.getByRole("region", { name: "Files" });
  const root = files.locator(".browse-heading").filter({ hasText: "E2E-Checkout" });
  if ((await root.getAttribute("aria-expanded")) !== "true") await root.click();
  await files.locator(".browse-row").filter({ hasText: "editable.txt" }).click();
  await expect(page.locator(".topbar-context")).toContainText("editable.txt", { timeout: 15_000 });
  const shown = () => page.locator(".topbar-context .topbar-name").textContent();
  // A reader names its file in the top bar and its Open row, not its session.
  await expect(page.locator(".topbar-context .topbar-name")).toHaveText("editable.txt");
  await expect(page.locator(".topbar-context .topbar-mark")).toHaveClass(/reader-view/);
  await expect(page.locator(".topbar-context")).toHaveAttribute(
    "title",
    /^editable\.txt\n.*\/editable\.txt\nE2E-Checkout · Main worktree\nSession: /,
  );
  const open = page.getByRole("tree", { name: "Agents" }).locator(".role-view.reader-view");
  await expect(open.locator(".tree-name")).toHaveText("editable.txt");
  const alive = (name: string) =>
    page.evaluate((session) => {
      const app = (
        window as unknown as {
          slopApp: { hub: { sessions: { get(): { name: string; runtime?: { alive: boolean } }[] } } };
        }
      ).slopApp;
      return app.hub.sessions.get().find((entry) => entry.name === session)?.runtime?.alive ?? false;
    }, name);
  // The pager pane becomes a session pane, then steps on; the session left behind
  // was never a reader and must keep running.
  const pager = (await shown())!;
  await page.keyboard.press("Alt+x");
  await expect.poll(shown).not.toBe(pager);
  const passed = (await shown())!;
  await page.keyboard.press("Alt+x");
  await expect.poll(shown).not.toBe(passed);
  await page.waitForTimeout(2_000);
  expect(await alive(passed)).toBe(true);
});

test("an editor outlives its pane and stops only after confirming", async ({ page }) => {
  if ((await page.getByRole("region", { name: "Files" }).count()) === 0) await page.keyboard.press("F2");
  const files = page.getByRole("region", { name: "Files" });
  const root = files.locator(".browse-heading").filter({ hasText: "E2E-Checkout" });
  if ((await root.getAttribute("aria-expanded")) !== "true") await root.click();
  await files.locator(".browse-row").filter({ hasText: "editable.txt" }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Edit", exact: true }).click();
  const session = () =>
    page.evaluate(() => {
      type Pane = { id: string; view: string; props: Record<string, string> };
      type Node = { panes?: Pane[]; children?: Node[] };
      const app = (window as unknown as { slopApp: { workspace: { layout: { get(): Node | null } } } }).slopApp;
      const all: Pane[] = [];
      const walk = (node: Node | null) => {
        if (!node) return;
        all.push(...(node.panes ?? []));
        node.children?.forEach(walk);
      };
      walk(app.workspace.layout.get());
      return all.find((entry) => entry.view === "terminal" && entry.props.intent === "edit")?.props.session ?? "";
    });
  await expect.poll(session, { timeout: 15_000 }).not.toBe("");
  const name = await session();
  const alive = () =>
    page.evaluate((target) => {
      const app = (
        window as unknown as {
          slopApp: { hub: { sessions: { get(): { name: string; runtime?: { alive: boolean } }[] } } };
        }
      ).slopApp;
      return app.hub.sessions.get().find((entry) => entry.name === target)?.runtime?.alive ?? false;
    }, name);
  await expect.poll(alive).toBe(true);

  // Closing the pane keeps the editor running and listed; middle-click asks before stopping it.
  // Earlier specs leave a pager row for the same file; the title tells the editor apart.
  const row = page
    .getByRole("tree", { name: "Agents" })
    .locator('.role-view[title*="Editor. Middle-click or Delete to stop it."]')
    .filter({ hasText: "editable.txt" });
  await expect(row).toHaveCount(1);
  await runPaletteCommand(page, "Pane: Close pane");
  await expect.poll(session).toBe("");
  await row.click({ button: "middle" });
  const kept = page.getByRole("dialog", { name: "Confirm" });
  await expect(kept).toContainText("Unsaved work will be lost.");
  await kept.getByRole("button", { name: "Cancel" }).click();
  await expect(row).toBeVisible();
  expect(await alive()).toBe(true);
  // Clicking the paneless editor row gives its session a pane again.
  await row.click();
  await expect.poll(session).toBe(name);

  await row.click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: "Close", exact: true })).toHaveCount(0);
  await page.getByRole("menuitem", { name: "Stop editor" }).click();
  const confirm = page.getByRole("dialog", { name: "Confirm" });
  await expect(confirm).toContainText("Unsaved work will be lost.");
  await confirm.getByRole("button", { name: "Confirm" }).click();
  await expect.poll(alive).toBe(false);
  // The daemon removes the stopped (ephemeral) editor session; its pane and row go with it.
  await expect.poll(session).toBe("");
  await expect(row).toHaveCount(0);
});

test("a restored reader pane whose session ended while away closes on connect", async ({ page }) => {
  type App = { workspace: { open(view: string, props: Record<string, string>): string; layout: { get(): unknown } } };
  const stale = "e2e-ended-reader";
  const holds = () =>
    page.evaluate((name) => {
      const app = (window as unknown as { slopApp: App }).slopApp;
      return JSON.stringify(app.workspace.layout.get() ?? null).includes(name);
    }, stale);
  // A pager pane saved in the layout, whose session the daemon no longer lists.
  await page.evaluate((name) => {
    (window as unknown as { slopApp: App }).slopApp.workspace.open("terminal", {
      session: name,
      reader: "files",
      intent: "view",
      path: "docs/ended.md",
      label: "ended.md",
    });
  }, stale);
  expect(await holds()).toBe(true);
  await page.reload();
  await expect(page.locator(".status")).toHaveText("connected");
  await expect.poll(holds).toBe(false);
});

test("CodeMirror opens a patch and saves edits only against the file the user read", async ({ page, pageErrors }) => {
  pageErrors.allow(/status of 400/);
  const restore = await keepSharedPreferences(page);
  try {
    await runPaletteCommand(page, "Settings: Appearance - Code");
    const settings = page.locator(".settings-page");
    await settings.getByRole("checkbox", { name: "Use CodeMirror for View, Diff and Edit" }).check();
    await settings.getByRole("button", { name: "Save" }).click();
    if (!(await page.getByRole("region", { name: "Files" }).count())) await page.keyboard.press("F2");
    const files = page.getByRole("region", { name: "Files" });
    const root = files.locator(".browse-heading").filter({ hasText: "E2E-Checkout" });
    if ((await root.getAttribute("aria-expanded")) !== "true") await root.click();
    const row = files.locator(".browse-row").filter({ hasText: "editable.txt" });
    await row.click();
    const visible = page.locator(".pane-host:not(.hidden)");
    const editor = visible.locator(".cm-content");
    await expect(editor).toHaveAttribute("contenteditable", "false");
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
      await editor.press("Control+a");
      await page.keyboard.insertText("new draft");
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
  } finally {
    await restore();
  }
});
