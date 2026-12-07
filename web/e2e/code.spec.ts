import { execFile } from "node:child_process";
import { rm, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { promisify } from "node:util";
import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { ErrorSchema, SessionConfigSchema, StoredStatesSchema } from "../src/protocol/gen/slopworld_pb";
import { cleaned, expect, type Page, test } from "./fixtures";

// Code panes with the shared code appearance and a storage folder rooted in Files.

const base = () => process.env.SLOPWORLD_E2E_URL!;
const checkout = () => dirname(process.env.SLOPWORLD_E2E_EDIT_FILE!);
const git = (...args: string[]) =>
  promisify(execFile)(
    "git",
    ["-c", "user.name=E2E", "-c", "user.email=e2e@example.invalid", "-c", "commit.gpgsign=false", ...args],
    { cwd: checkout(), timeout: 5_000 },
  );

test.beforeEach(async ({ page }) => {
  await page.goto(base());
  await expect(page.locator(".status")).toHaveText("connected");
});

async function codeSettings(page: Page) {
  await page.keyboard.press("Control+Backquote");
  const palette = page.getByRole("dialog", { name: "Command palette" });
  await palette.getByRole("textbox").fill("Settings: Appearance - Code");
  await palette.getByText("Settings: Appearance - Code", { exact: true }).click();
  return page.locator(".settings-page");
}

async function openInFiles(page: Page, name: string) {
  if ((await page.getByRole("region", { name: "Files" }).count()) === 0) await page.keyboard.press("F2");
  const files = page.getByRole("region", { name: "Files" });
  const root = files.locator(".browse-heading").filter({ hasText: "E2E-Checkout" });
  if ((await root.getAttribute("aria-expanded")) !== "true") await root.click();
  await files.locator(".browse-row").filter({ hasText: name }).click();
}

test("code panes follow the shared line-number setting", async ({ page }) => {
  await openInFiles(page, "editable.txt");
  const pane = page.locator(".pane-host:not(.hidden) .code-reader");
  await expect(pane.locator(".cm-content")).toContainText("second line", { timeout: 15_000 });
  await expect(pane.locator(".cm-lineNumbers")).toBeVisible();
  const settings = await codeSettings(page);
  const numbers = settings.getByRole("checkbox", { name: "Show line numbers" });
  try {
    await numbers.uncheck();
    await settings.getByRole("button", { name: "Save" }).click();
    await page.getByRole("tree", { name: "Agents" }).locator(".role-view").filter({ hasText: "editable.txt" }).click();
    await expect(pane).toHaveClass(/hide-numbers/);
    await expect(pane.locator(".cm-lineNumbers")).toBeHidden();
  } finally {
    const again = await codeSettings(page);
    await again.getByRole("checkbox", { name: "Show line numbers" }).check();
    await again.getByRole("button", { name: "Save" }).click();
  }
});

test("a failed commit keeps the typed message, and the retry checks what the field shows", async ({ page }) => {
  const file = join(checkout(), "prompt-draft.txt");
  await writeFile(file, "draft\n");
  await git("add", "prompt-draft.txt");
  try {
    await page.locator(".sidebar-tabs").getByRole("button", { name: "Git" }).click();
    const panel = page.getByRole("region", { name: "Git" });
    const heading = panel.locator(".browse-heading").filter({ hasText: "E2E-Checkout" });
    await heading.click({ button: "right" });
    await page.getByRole("menuitem", { name: "Refresh", exact: true }).click();
    await expect(panel.locator(".browse-row").filter({ hasText: "prompt-draft.txt" })).toBeVisible();
    await heading.click({ button: "right" });
    await page.getByRole("menuitem", { name: "Commit staged changes" }).click();
    const dialog = page.getByRole("dialog", { name: /^Commit / });
    const field = dialog.getByRole("textbox");
    await field.fill("First careful message");

    // Unstaged behind the dialog's back: the daemon refuses the commit.
    await git("reset", "--quiet", "prompt-draft.txt");
    await dialog.getByRole("button", { name: "Commit" }).click();
    await expect(dialog.locator(".status-line.error")).toBeVisible();
    await expect(field).toHaveValue("First careful message");

    await git("add", "prompt-draft.txt");
    await field.fill("");
    await dialog.getByRole("button", { name: "Commit" }).click();
    await expect(dialog.locator(".status-line.error")).toHaveText("Enter a commit message.");
    await dialog.getByRole("button", { name: "Cancel" }).click();
    await expect(dialog).toBeHidden();
    // The fixture checkout may have no commits at all.
    const log = await git("log", "--format=%s").catch(() => ({ stdout: "" }));
    expect(log.stdout).not.toContain("First careful message");
  } finally {
    const committed = await git("cat-file", "-e", "HEAD:prompt-draft.txt").then(
      () => true,
      () => false,
    );
    if (committed) {
      await git("rm", "--quiet", "-f", "prompt-draft.txt");
      await git("commit", "--quiet", "-m", "Remove prompt-draft.txt");
    } else {
      await git("reset", "--quiet", "--", "prompt-draft.txt");
      await rm(file, { force: true });
    }
  }
});

test("Storage Explore roots Files at the folder until Show projects", async ({ page }) => {
  const name = "storage-probe";
  const post = async (path: string, data?: Uint8Array) => {
    const response = await page.request.post(`${base()}/api/${path}`, {
      headers: { "content-type": "application/x-protobuf" },
      data: data ? Buffer.from(data) : undefined,
    });
    if (!response.ok())
      throw new Error(`${path}: ${response.status()} ${fromBinary(ErrorSchema, await response.body()).error}`);
  };
  await post(
    "sessions",
    toBinary(
      SessionConfigSchema,
      create(SessionConfigSchema, {
        name,
        project: "E2E-Checkout",
        cmd: "/bin/sleep 600",
        network: "host",
        autostart: false,
      }),
    ),
  );
  try {
    // A private home exists after the first launch.
    await post(`sessions/${name}/start`);
    const entry = async () =>
      fromBinary(
        StoredStatesSchema,
        await (await page.request.get(`${base()}/api/state?sizes=false`)).body(),
      ).entries.find((each) => each.kind === "active" && each.session === name && each.path);
    await expect.poll(entry, { timeout: 15_000 }).toBeTruthy();
    const { path, project } = (await entry())!;
    await writeFile(join(path, "probe-note.txt"), "stored note\n");

    await page.keyboard.press("Control+Backquote");
    const palette = page.getByRole("dialog", { name: "Command palette" });
    await palette.getByRole("textbox").fill("Settings: Storage");
    await palette.getByText("Settings: Storage", { exact: true }).click();
    const row = page.locator(".settings-page").getByRole("row").filter({ hasText: path });
    await row.getByRole("button", { name: "Explore" }).click();

    // The root is labelled by project, then session, then key.
    const files = page.getByRole("region", { name: "Files" });
    const heading = files.locator(".browse-heading");
    await expect(heading).toHaveCount(1);
    expect((await heading.getAttribute("title"))?.startsWith(path + "\n")).toBe(true);
    await expect(heading).toContainText(project ?? name);
    await files.locator(".browse-row").filter({ hasText: "probe-note.txt" }).click();
    await expect(page.locator(".pane-host:not(.hidden) .cm-content")).toContainText("stored note", {
      timeout: 15_000,
    });

    await heading.click({ button: "right" });
    await page.getByRole("menuitem", { name: "Show projects" }).click();
    const back = files.locator(".browse-heading").filter({ hasText: "E2E-Checkout" });
    await expect(back).toHaveCount(1);
    expect(await back.getAttribute("title")).toContain(checkout());
  } finally {
    await post(`sessions/${name}/stop`).catch(() => {});
    await cleaned(await page.request.delete(`${base()}/api/sessions/${name}`));
  }
});
