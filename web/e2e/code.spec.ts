import { execFile } from "node:child_process";
import { rm, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { promisify } from "node:util";
import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { ErrorSchema, SessionConfigSchema, StoredStatesSchema } from "../src/protocol/gen/slopworld_pb";
import { cleaned, expect, type Page, test } from "./fixtures";

// Host readers with the shared code appearance and a storage folder rooted in Files.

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

/** A session's live screen lines from the page's own feed, escapes removed. */
function screen(page: Page, session: string) {
  return page.evaluate((name) => {
    type Feed = { live: { get(): { lines: readonly string[] } | null } };
    const app = (
      window as unknown as { slopApp: { hub: { openTerminal(name: string): { feed: Feed; release(): void } } } }
    ).slopApp;
    const { feed, release } = app.hub.openTerminal(name);
    try {
      return (feed.live.get()?.lines ?? []).map((line) =>
        line.replace(/\x1b\[[0-9;:?]*[A-Za-z]|\x1b\][^\x07]*\x07/g, "").trimEnd(),
      );
    } finally {
      release();
    }
  }, session);
}

/** A reader pane's session and the command line the daemon runs for it. */
function readerSession(page: Page, match: { intent: string; path?: string; scopePrefix?: string }) {
  return page.evaluate((match) => {
    type Pane = { id: string; view: string; props: Record<string, string> };
    type Node = { panes?: Pane[]; children?: Node[] };
    type Session = { name: string; launch?: { cmd?: string; command?: string } };
    const app = (
      window as unknown as {
        slopApp: {
          workspace: { layout: { get(): Node | null } };
          hub: { sessions: { get(): Session[] } };
        };
      }
    ).slopApp;
    const all: Pane[] = [];
    const walk = (node: Node | null) => {
      if (!node) return;
      all.push(...(node.panes ?? []));
      node.children?.forEach(walk);
    };
    walk(app.workspace.layout.get());
    const pane = all.find(
      ({ view, props }) =>
        view === "terminal" &&
        props.intent === match.intent &&
        (match.path === undefined || props.path === match.path) &&
        (match.scopePrefix === undefined || props.scope?.startsWith(match.scopePrefix)),
    );
    if (!pane) return null;
    const session = app.hub.sessions.get().find(({ name }) => name === pane.props.session);
    return {
      pane: pane.id,
      session: pane.props.session ?? "",
      cmd: session?.launch?.cmd || session?.launch?.command || "",
    };
  }, match);
}

async function codeSettings(page: Page) {
  await page.keyboard.press("Control+Shift+p");
  const palette = page.getByRole("dialog", { name: "Command palette" });
  await palette.getByRole("textbox").fill("Settings: Appearance - Code");
  await palette.getByText("Settings: Appearance - Code", { exact: true }).click();
  return page.locator(".settings-page");
}

async function choose(page: Page, field: string, option: RegExp) {
  await page.locator(".settings-page").getByRole("button", { name: field, exact: true }).click();
  await page.getByRole("menuitemcheckbox", { name: option }).click();
}

async function save(page: Page, restart: "Yes" | "No" | null) {
  await page.locator(".settings-page").getByRole("button", { name: "Save" }).click();
  if (restart)
    await page.getByRole("dialog", { name: "Apply reader settings" }).getByRole("button", { name: restart }).click();
}

async function openInFiles(page: Page, name: string) {
  if ((await page.getByRole("region", { name: "Files" }).count()) === 0) await page.keyboard.press("F2");
  const files = page.getByRole("region", { name: "Files" });
  const root = files.locator(".browse-heading").filter({ hasText: "E2E-Checkout" });
  if ((await root.getAttribute("aria-expanded")) !== "true") await root.click();
  await files.locator(".browse-row").filter({ hasText: name }).click();
}

test("the code reader follows the shared line-number and bat theme settings", async ({ page }) => {
  test.setTimeout(90_000);
  const settings = await codeSettings(page);
  try {
    // bat pages and highlights; its theme list comes from the daemon host.
    await choose(page, "Pager", /^bat$/);
    await choose(page, "Syntax highlighter", /^bat$/);
    await settings.getByRole("checkbox", { name: "Show line numbers" }).uncheck();
    await expect(settings.getByRole("button", { name: "Syntax theme", exact: true })).toBeVisible();
    await choose(page, "Syntax theme", /^Nord$/);
    await save(page, null);

    await openInFiles(page, "editable.txt");
    const view = { intent: "view", path: "editable.txt" };
    await expect.poll(() => readerSession(page, view), { timeout: 15_000 }).not.toBeNull();
    const plain = (await readerSession(page, view))!;
    expect(plain.cmd).toContain("--style=plain");
    expect(plain.cmd).toContain("--theme='Nord'");
    await expect.poll(() => screen(page, plain.session), { timeout: 15_000 }).toContain("original");

    // Line numbers back on and the theme back to Auto (bat's ANSI): the open pager restarts with them.
    await codeSettings(page);
    await settings.getByRole("checkbox", { name: "Show line numbers" }).check();
    await choose(page, "Syntax theme", /^Auto \(ANSI\)$/);
    await save(page, "Yes");
    await expect
      .poll(async () => (await readerSession(page, view))?.session, { timeout: 15_000 })
      .not.toBe(plain.session);
    const numbered = (await readerSession(page, view))!;
    expect(numbered.pane).toBe(plain.pane);
    expect(numbered.cmd).toContain("--style=numbers");
    expect(numbered.cmd).toContain("--theme='ansi'");
    await expect
      .poll(async () => (await screen(page, numbered.session)).some((row) => /^\s*1\s+original$/.test(row)), {
        timeout: 15_000,
      })
      .toBe(true);
  } finally {
    // The daemon config and shared preferences are shared by later specs.
    await codeSettings(page);
    await settings.getByRole("checkbox", { name: "Show line numbers" }).check();
    const theme = settings.getByRole("button", { name: "Syntax theme", exact: true });
    if (await theme.isVisible()) await choose(page, "Syntax theme", /^Auto \(ANSI\)$/);
    await choose(page, "Pager", /^Auto/);
    await choose(page, "Syntax highlighter", /^Auto/);
    const saveButton = page.locator(".settings-page").getByRole("button", { name: "Save" });
    if (await saveButton.isEnabled()) await saveButton.click();
    const offer = page.getByRole("dialog", { name: "Apply reader settings" });
    if (await offer.isVisible().catch(() => false)) await offer.getByRole("button", { name: "No" }).click();
  }
});

test("a Git diff runs through delta with its own line numbers", async ({ page }) => {
  const file = join(checkout(), "delta.txt");
  await writeFile(file, "kept line\nold line\n");
  await git("add", "delta.txt");
  await git("commit", "--quiet", "-m", "Add delta.txt", "--", "delta.txt");
  try {
    await writeFile(file, "kept line\nnew line\n");
    await page.locator(".sidebar-tabs").getByRole("button", { name: "Git" }).click();
    const panel = page.getByRole("region", { name: "Git" });
    await panel.locator(".browse-heading").filter({ hasText: "E2E-Checkout" }).click({ button: "right" });
    await page.getByRole("menuitem", { name: "Refresh", exact: true }).click();
    const row = panel.locator(".browse-row").filter({ hasText: "delta.txt" });
    await row.click({ button: "right" });
    await page.getByRole("menuitem", { name: "Diff", exact: true }).click();
    const diff = { intent: "diff" };
    await expect.poll(() => readerSession(page, diff), { timeout: 15_000 }).not.toBeNull();
    const { cmd, session } = (await readerSession(page, diff))!;
    // The diff names its file, with the diff mark, in the top bar and the Open row.
    await expect(page.locator(".topbar-context .topbar-name")).toHaveText("delta.txt");
    await expect(page.locator(".topbar-context .topbar-mark")).toHaveClass(/reader-diff/);
    await expect(page.getByRole("tree", { name: "Agents" }).locator(".role-view.reader-diff .tree-name")).toHaveText(
      "delta.txt",
    );
    expect(cmd).toMatch(/^env (BAT_THEME='[^']*' )?LESSANSIENDCHARS=mK DELTA_PAGER='/);
    expect(cmd).toContain("git -c delta.line-numbers=true");
    expect(cmd).toContain("core.pager=LESS=R delta --paging=always");
    // delta draws both sides with their line numbers.
    await expect
      .poll(async () => (await screen(page, session)).some((row) => row.includes("new line")), { timeout: 15_000 })
      .toBe(true);
    expect((await screen(page, session)).some((row) => row.includes("old line"))).toBe(true);
  } finally {
    await git("rm", "--quiet", "-f", "delta.txt");
    await git("commit", "--quiet", "-m", "Remove delta.txt");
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

    // The retry checks exactly the text the field shows: an emptied field is refused,
    // not committed with the earlier hidden message.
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

    await page.keyboard.press("Control+Shift+p");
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
    const stored = { intent: "view", path: "probe-note.txt", scopePrefix: "storage:" };
    await expect.poll(async () => (await readerSession(page, stored))?.session, { timeout: 15_000 }).toBeTruthy();
    const reader = (await readerSession(page, stored))!.session;
    await expect
      .poll(async () => (await screen(page, reader)).some((row) => row.endsWith("stored note")), { timeout: 15_000 })
      .toBe(true);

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
