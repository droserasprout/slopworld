// Agent, template, worker and project editors against the private daemon.
import { execFile } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdir, rm, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { promisify } from "node:util";
import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import {
  BoardCatalogSchema,
  ConfigResultSchema,
  ErrorSchema,
  LibraryReplySchema,
} from "../src/protocol/gen/slopworld_pb";
import { openAllFiles } from "./codeScreen";
import {
  cleaned,
  expect,
  type Locator,
  openClient,
  openNew,
  type Page,
  PROTOBUF,
  removeTemplate,
  test,
} from "./fixtures";

const run = promisify(execFile);
const base = () => process.env.SLOPWORLD_E2E_URL!;
const project = "E2E-Checkout";
/** An agent's row in its project; one that exited has another under "Needs you". */
const row = (page: Page, session: string) =>
  page.locator(`.node-tree [data-session="${session}"]:not([id^="tree-row-attention"])`);

test.beforeEach(async ({ page }) => {
  await openClient(page);
});

// Remove what the tests created; every cleanup must succeed or find the item gone.
test.afterAll(async ({ request }) => {
  const failures: string[] = [];
  const call = async (method: "post" | "delete", path: string, ...tolerated: number[]) => {
    const response = await request[method](base() + path, { headers: PROTOBUF });
    await cleaned(response, ...tolerated).catch((error: Error) => failures.push(error.message.split("\n")[0]!));
  };
  for (const name of [
    "editor-agent-renamed",
    "editor-agent",
    "editor-from-template",
    "editor-one-shot",
    "editor-submit",
    "editor-autostart",
    "editor-refused",
    "editor-refused-autostart",
  ]) {
    await call("post", `/api/sessions/${name}/stop`, 409);
    await call("delete", `/api/sessions/${name}`);
  }
  for (const name of ["editor-template", "editor-worker-template"]) {
    await removeTemplate(request, name).catch((error: Error) => failures.push(error.message.split("\n")[0]!));
  }
  for (const name of ["editor-prompt", "editor-shell", "editor-count"]) await call("delete", `/api/library/${name}`);
  for (const name of ["Editor-Project", "Submit-Project"]) await call("delete", `/api/projects/${name}`);
  expect(failures).toEqual([]);
});

/** Choose an option of a kit selector (`Field` label → menu button). */
const selector = (scope: Locator, label: string) =>
  scope
    .locator("label.field")
    .filter({ has: scope.page().locator(".field-label").getByText(label, { exact: true }) })
    .locator("button.selector");

const input = (scope: Locator, label: string) =>
  scope
    .locator("label.field")
    .filter({ has: scope.page().locator(".field-label").getByText(label, { exact: true }) })
    .locator("input, textarea")
    .first();

async function pick(page: Page, scope: Locator, label: string, option: string | RegExp) {
  await selector(scope, label).click();
  const item = page.getByRole("menu").last().locator("[role^=menuitem]").filter({ hasText: option }).first();
  await item.click();
}

/** A row of segments; every choice is one click. */
const segment = (scope: Locator, label: string, option: string) =>
  scope.getByRole("radiogroup", { name: label, exact: true }).getByRole("radio", { name: option, exact: true });

async function savedSession(page: Page, name: string) {
  const reply = fromBinary(ConfigResultSchema, await (await page.request.get(base() + "/api/config")).body());
  return reply.values?.session.find((session) => session.name === name);
}

/** The paths of the page's start requests, as they are sent. */
function startRequests(page: Page): string[] {
  const starts: string[] = [];
  page.on("request", (request) => {
    const { pathname } = new URL(request.url());
    if (request.method() === "POST" && /^\/api\/sessions\/[^/]+\/start$/.test(pathname)) starts.push(pathname);
  });
  return starts;
}

test("the agent editor saves every tab and reopens with the saved values", async ({ page }) => {
  const name = "editor-agent";
  await openNew(page, "~");
  await page.getByRole("menuitem", { name: "Agent", exact: true }).click();
  await page.getByRole("menuitem", { name: /^Custom/ }).click();
  const dialog = page.getByRole("dialog", { name: "New agent" });
  await expect(dialog.getByRole("tab")).toHaveText(["General", "Sandbox", "Resource limits", "Permissions", "Preview"]);

  // Saving without a project names both requirements.
  await input(dialog, "Name").fill(name);
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await expect(dialog.getByRole("status")).toContainText("Enter an agent name and project.");

  await pick(page, dialog, "Project", project);
  await expect(selector(dialog, "Worktree")).toHaveText(/Main checkout/);
  await expect(dialog.getByText("If blank, the daemon runs its default agent.")).toBeVisible();
  await input(dialog, "Command line override").fill("/bin/sh -c 'sleep 600'");
  await expect(
    dialog.getByText("This custom command does not use an app preset or its sandbox settings."),
  ).toBeVisible();
  await input(dialog, "Arguments").fill("--flag 'two words'");
  await dialog.getByRole("checkbox", { name: "Persistent /tmp" }).check();

  await dialog.getByRole("tab", { name: "Sandbox" }).click();
  // Host network: the fixture daemon has no pasta for the private network.
  await pick(page, dialog, "Network", /^Host network/);
  await pick(page, dialog, "DNS", "Custom DNS servers");
  await input(dialog, "DNS servers").fill("1.1.1.1 1.1.1.1");
  await expect(dialog.getByRole("heading", { name: "Presets" })).toBeVisible();

  await dialog.getByRole("tab", { name: "Resource limits" }).click();
  await input(dialog, "Memory (MiB)").fill("-5");
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await expect(dialog.getByRole("status")).toContainText("Resource limits must be positive whole numbers");
  await input(dialog, "Memory (MiB)").fill("512");
  await input(dialog, "Max processes and threads").fill("256");
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await expect(dialog.getByRole("status")).toContainText("DNS: servers must be unique.");
  await dialog.getByRole("tab", { name: "Sandbox" }).click();
  await input(dialog, "DNS servers").fill("1.1.1.1, 9.9.9.9");

  await dialog.getByRole("tab", { name: "Permissions" }).click();
  // A new agent reaches its project.
  await expect(segment(dialog, "Delete agents", "Project")).toBeChecked();
  await expect(segment(dialog, "Manage worktrees", "Project")).toBeChecked();
  await segment(dialog, "Board access", "Read").check();
  await segment(dialog, "Type in terminals", "All").check();
  await segment(dialog, "Delete agents", "Deny").check();
  await segment(dialog, "Manage worktrees", "All").check();
  await segment(dialog, "Visible boards", "All").check();
  await segment(dialog, "Spawn workers", "Deny").check();

  await dialog.getByRole("tab", { name: "Preview" }).click();
  const preview = dialog.locator(".agent-preview");
  await expect(preview).toBeVisible();
  await expect(preview).toContainText("1.1.1.1");
  await dialog.getByRole("button", { name: "Refresh preview" }).click();
  await expect(preview).toBeVisible();

  // The new agent starts, but the fixture daemon cannot apply per-agent limits (no user systemd
  // scope), so its process exits at once.
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await expect(dialog).toHaveCount(0);
  await expect(page.getByRole("group", { name: `${name} is stopped` })).toBeVisible();
  await expect(row(page, name)).toHaveClass(/\bdown\b/);

  const saved = await savedSession(page, name);
  expect(saved).toMatchObject({
    project,
    cmd: "/bin/sh -c 'sleep 600'",
    args: "--flag 'two words'",
    persistentTmp: true,
    network: "host",
    dns: { mode: "servers", servers: ["1.1.1.1", "9.9.9.9"] },
    limits: { memoryMb: 512, pids: 256 },
  });
  expect(saved?.permissions).toMatchObject({
    boardAccess: "read",
    terminal: "all_agents",
    delete: "deny",
    // Untouched rows save the default they showed.
    followup: "project_agents",
    boards: "all",
    spawn: "deny",
    worktrees: "all",
    land: "project",
    flows: "project",
  });

  // Reopen: the form seeds from the saved config.
  await row(page, name).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Edit", exact: true }).click();
  const edit = page.getByRole("dialog", { name: `Edit '${name}'` });
  await expect(input(edit, "Command line override")).toHaveValue("/bin/sh -c 'sleep 600'");
  await expect(edit.getByRole("checkbox", { name: "Persistent /tmp" })).toBeChecked();
  await expect(edit.getByRole("button", { name: "Reset private state" })).toBeVisible();
  await edit.getByRole("tab", { name: "Sandbox" }).click();
  await expect(selector(edit, "Network")).toHaveText(/Host network/);
  await expect(input(edit, "DNS servers")).toHaveValue("1.1.1.1, 9.9.9.9");
  await edit.getByRole("tab", { name: "Resource limits" }).click();
  await expect(input(edit, "Memory (MiB)")).toHaveValue("512");
  await edit.getByRole("tab", { name: "Permissions" }).click();
  await expect(segment(edit, "Board access", "Read")).toBeChecked();
  await expect(segment(edit, "Type in terminals", "All")).toBeChecked();
  await expect(segment(edit, "Spawn workers", "Deny")).toBeChecked();
  // Clear the limits to start it. Saving an edit does not start the agent.
  await edit.getByRole("tab", { name: "Resource limits" }).click();
  await input(edit, "Memory (MiB)").fill("");
  await input(edit, "Max processes and threads").fill("");
  await edit.getByRole("button", { name: "Save", exact: true }).click();
  await expect(edit).toHaveCount(0);
  expect((await savedSession(page, name))?.limits).toBeUndefined();
  await expect(row(page, name)).toHaveClass(/\bdown\b/);

  // Start it and open its terminal.
  await row(page, name).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Start", exact: true }).click();
  await expect(row(page, name)).not.toHaveClass(/\bdown\b/);
  await row(page, name).click();
  await expect(page.getByRole("textbox", { name: `Terminal input for ${name}` })).toBeVisible();

  // A running agent keeps its name; stop it, then rename.
  await row(page, name).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Edit", exact: true }).click();
  const running = page.getByRole("dialog", { name: `Edit '${name}'` });
  await expect(input(running, "Name")).toBeDisabled();
  await running.getByRole("button", { name: "Cancel" }).click();
  await row(page, name).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Stop", exact: true }).click();
  await expect(row(page, name)).toHaveClass(/\bdown\b/);
  await row(page, name).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Edit", exact: true }).click();
  const renaming = page.getByRole("dialog", { name: `Edit '${name}'` });
  await input(renaming, "Name").fill(name + "-renamed");
  await renaming.getByRole("button", { name: "Save", exact: true }).click();
  await expect(renaming).toHaveCount(0);
  await expect(row(page, name + "-renamed")).toBeVisible();
  await expect(row(page, name)).toHaveCount(0);
  expect(await savedSession(page, name)).toBeUndefined();

  // Save as template captures the agent's settings.
  await row(page, name + "-renamed").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Edit", exact: true }).click();
  const again = page.getByRole("dialog", { name: `Edit '${name}-renamed'` });
  await again.getByRole("button", { name: "Save as template" }).click();
  const template = page.getByRole("dialog", { name: "Save agent as template" });
  await template.getByRole("textbox").fill("editor-template");
  await template.getByRole("button", { name: "Save", exact: true }).click();
  await expect(template).toHaveCount(0);
  await again.getByRole("button", { name: "Cancel" }).click();
  const templates = await (await page.request.get(base() + "/api/templates")).body();
  expect(Buffer.from(templates).toString("latin1")).toContain("editor-template");
});

test("a template saves, reloads, creates an agent and spawns a worker that leaves on exit", async ({ page }) => {
  const template = "editor-worker-template";
  // It runs in the project's checkout until the test creates the file.
  const done = join(dirname(process.env.SLOPWORLD_E2E_EDIT_FILE!), "one-shot-done");
  const untilDone = `python3 -c 'import os, time; [time.sleep(0.2) for _ in iter(lambda: os.path.exists("one-shot-done"), True)]'`;
  await openNew(page, "~");
  await page.getByRole("menuitem", { name: /^Library/ }).click();
  await page.getByRole("menuitem", { name: "Agent template" }).click();
  const dialog = page.getByRole("dialog", { name: "New template" });
  await expect(input(dialog, "Template name")).toBeVisible();
  await expect(dialog.getByText("If blank, a new agent uses the destination daemon's default command.")).toBeVisible();
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await expect(dialog.getByRole("status")).toContainText("Enter a template name.");
  await input(dialog, "Template name").fill(template);
  await input(dialog, "Description").fill("short worker");
  await input(dialog, "Command line override").fill(untilDone);
  // Templates keep a tri-state per flag: Session default / Enabled / Disabled.
  await pick(page, dialog, "Persistent /tmp", "Enabled");
  // The fixture daemon has no private-network helper (pasta); host network starts anywhere.
  await dialog.getByRole("tab", { name: "Sandbox" }).click();
  await pick(page, dialog, "Network", /^Host network/);
  await dialog.getByRole("tab", { name: "Permissions" }).click();
  await expect(segment(dialog, "Spawn workers", "Project")).toBeChecked();
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await expect(dialog).toHaveCount(0);

  // Edit: Reload drops the draft and reads the saved template again.
  await page
    .getByRole("navigation", { name: "Screens" })
    .getByRole("button", { name: /^Library/ })
    .click();
  const library = page.getByRole("region", { name: "Library" });
  const entry = library.locator(".browse-row").filter({ hasText: template });
  await entry.click({ button: "right" });
  await page.getByRole("menuitem", { name: "Edit", exact: true }).click();
  const edit = page.getByRole("dialog", { name: "Edit template" });
  await expect(input(edit, "Description")).toHaveValue("short worker");
  await input(edit, "Description").fill("draft text");
  await edit.getByRole("button", { name: "Reload" }).click();
  await expect(input(edit, "Description")).toHaveValue("short worker");
  await expect(selector(edit, "Persistent /tmp")).toHaveText(/Enabled/);
  await edit.getByRole("button", { name: "Cancel" }).click();

  // Create agent copies the template once.
  await entry.click({ button: "right" });
  await page.getByRole("menuitem", { name: "Create agent" }).click();
  const agent = page.getByRole("dialog", { name: "New agent" });
  await expect(agent.getByText(`Template: ${template}. This agent copies its settings once.`)).toBeVisible();
  await expect(input(agent, "Command line override")).toHaveValue(untilDone);
  await expect(agent.getByRole("checkbox", { name: "Persistent /tmp" })).toBeChecked();
  await input(agent, "Name").fill("editor-from-template");
  await pick(page, agent, "Project", project);
  await agent.getByRole("tab", { name: "Permissions" }).click();
  await segment(agent, "Spawn workers", "Deny").check();
  await agent.getByRole("button", { name: "Save", exact: true }).click();
  await expect(agent).toHaveCount(0);
  expect(await savedSession(page, "editor-from-template")).toMatchObject({
    cmd: untilDone,
    persistentTmp: true,
  });

  // Spawn a one-shot worker from the project header: it appears, runs, and is removed on exit.
  await page.keyboard.press("F1");
  const tree = page.getByRole("tree", { name: "Agents" });
  await tree.locator(".tree-head").filter({ hasText: project }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Spawn worker" }).click();
  const spawn = page.getByRole("dialog", { name: "Spawn worker" });
  await expect(selector(spawn, "Caller")).toHaveText(/You \(host\)/);
  await pick(page, spawn, "Template", template);
  // A caller that may not spawn says so, and the choice of template outlives the visit.
  await pick(page, spawn, "Caller", /^editor-from-template/);
  await expect(spawn.getByText("editor-from-template is not allowed to spawn workers.")).toBeVisible();
  await pick(page, spawn, "Caller", "You (host)");
  await expect(selector(spawn, "Template")).toContainText(template);
  await input(spawn, "Worker name").fill("editor-one-shot");
  await pick(page, spawn, "Worktree", "Main checkout");
  await expect(input(spawn, "Base revision")).toHaveCount(0);
  // The daemon appends the task text to the command line; `sh -c` ignores it.
  await input(spawn, "Task").fill("Exit once the file is there.");
  await spawn.getByRole("checkbox", { name: "Keep worker after exit" }).uncheck();
  await spawn.getByRole("button", { name: /^(Spawn|Spawn worker|Save)$/ }).click();
  await expect(spawn).toHaveCount(0);
  const oneShot = row(page, "editor-one-shot");
  await expect(oneShot).toBeVisible();
  // It runs (not a failed start) before the daemon removes it on exit.
  await expect(oneShot).not.toHaveClass(/\bdown\b/);
  await page.waitForTimeout(3_000);
  await expect(oneShot).toBeVisible();
  try {
    await writeFile(done, "");
    await expect(oneShot).toHaveCount(0, { timeout: 60_000 });
  } finally {
    await rm(done, { force: true });
  }
});

test("the project editor saves mounts, a board and worktrees, and previews a temporary directory", async ({ page }) => {
  const root = dirname(dirname(process.env.SLOPWORLD_E2E_EDIT_FILE!));
  const repo = join(root, "editor-repo");
  await mkdir(repo, { recursive: true });
  const git = (...args: string[]) =>
    run("git", [
      "-c",
      "user.name=E2E",
      "-c",
      "user.email=e2e@example.invalid",
      "-c",
      "commit.gpgsign=false",
      "-C",
      repo,
      ...args,
    ]);
  await git("init", "--quiet");
  await writeFile(join(repo, "README"), "editor fixture\n");
  await git("add", "README");
  await git("commit", "--quiet", "-m", "fixture");
  const name = "Editor-Project";

  await openNew(page, "~");
  await page.getByRole("menuitem", { name: "Project…" }).click();
  const dialog = page.getByRole("dialog", { name: "New project" });
  await expect(dialog.getByRole("tab")).toHaveText([
    "General",
    "Access",
    "Checks",
    "Boards",
    "Worktrees",
    "Instructions",
  ]);
  await input(dialog, "Name").fill(name);

  // The daemon-side Browse dialog walks to the fixture and fills Directory.
  await dialog.getByRole("button", { name: "Choose directory" }).click();
  const browse = page.getByRole("dialog", { name: "Choose a directory" });
  // The daemon runs with HOME at the fixture root, where browsing starts.
  await browse.getByPlaceholder("Filter").fill("editor");
  // Enter would pick the current directory (`AcceptOnEnter(UseCurrent)`); the button filters.
  await browse.getByRole("button", { name: "Filter", exact: true }).click();
  await browse
    .getByRole("group", { name: "Directories" })
    .getByRole("button", { name: "editor-repo", exact: true })
    .click();
  await expect(browse.locator(".browse-path")).toHaveText(repo);
  await browse.getByRole("button", { name: "Use this directory" }).click();
  await expect(input(dialog, "Directory")).toHaveValue(repo);

  await dialog.getByRole("tab", { name: "Access" }).click();
  await expect(dialog.locator(".mount-row").first().locator("input").first()).toHaveValue(repo);
  await dialog.getByRole("button", { name: "Add path" }).click();
  const extra = dialog.locator(".mount-row").nth(1);
  await input(extra, "From").fill("/usr/share");
  await input(extra, "To").fill("/opt/share");
  await pick(page, extra, "Access", "Read-only");
  await dialog.getByRole("button", { name: "Add path" }).click();
  const cache = dialog.locator(".mount-row").nth(2);
  await input(cache, "To").fill(".cache/tool");
  await pick(page, cache, "Access", "Cache");
  await dialog.getByRole("tab", { name: "Instructions" }).click();
  await dialog.getByRole("textbox", { name: "Instructions" }).fill("Speak plainly.");
  await dialog.getByRole("tab", { name: "Boards" }).click();
  await expect(dialog.getByText("Save the project before managing its board.")).toBeVisible();
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await expect(dialog).toHaveCount(0);

  const saved = async () =>
    fromBinary(ConfigResultSchema, await (await page.request.get(base() + "/api/config")).body()).values?.project.find(
      (entry) => entry.name === name,
    );
  const stored = await saved();
  expect(stored?.dir).toBe(repo);
  expect(stored?.instructions).toBe("Speak plainly.");
  expect(stored?.mounts).toEqual(
    expect.arrayContaining([
      expect.objectContaining({ from: "/usr/share", to: "/opt/share", mode: "ro" }),
      expect.objectContaining({ to: ".cache/tool", mode: "cache" }),
    ]),
  );

  // Edit: enable the board, then manage worktrees on the saved project.
  await page.keyboard.press("F1");
  await page
    .getByRole("tree", { name: "Agents" })
    .locator(".tree-head")
    .filter({ hasText: name })
    .click({ button: "right" });
  await page.getByRole("menuitem", { name: "Edit", exact: true }).click();
  const edit = page.getByRole("dialog", { name: `Edit '${name}'` });
  await expect(edit.getByRole("checkbox", { name: /^Temporary/ })).toBeDisabled();
  await edit.getByRole("tab", { name: "Boards" }).click();
  await edit.getByRole("checkbox", { name: "Enable board" }).check();
  await input(edit, "Prefix").fill("EP");
  await edit.getByRole("tab", { name: "Worktrees" }).click();
  await edit.getByRole("button", { name: "Create", exact: true }).click();
  const create = page.getByRole("dialog", { name: "Create worktree" });
  await expect(input(create, "Base revision")).toHaveValue("HEAD");
  await input(create, "Name (optional)").fill("feature");
  await create.getByRole("button", { name: "Create", exact: true }).click();
  await expect(create).toHaveCount(0);
  const rows = edit.getByRole("row");
  const feature = rows.filter({ hasText: "feature" });
  await expect(feature).toBeVisible({ timeout: 60_000 });
  await expect(feature.getByRole("button", { name: "Rename" })).toBeEnabled({ timeout: 60_000 });
  await feature.getByRole("button", { name: "Rename" }).click();
  const rename = page.getByRole("dialog", { name: "Rename worktree" });
  await input(rename, "Name").fill("renamed");
  await rename.getByRole("button", { name: "Rename", exact: true }).click();
  await expect(rename).toHaveCount(0);
  const renamed = rows.filter({ hasText: "renamed" });
  await expect(renamed).toBeVisible({ timeout: 60_000 });
  await renamed.getByRole("button", { name: "Remove" }).click();
  await page.getByRole("dialog", { name: "Remove worktree" }).getByRole("button", { name: "Remove worktree" }).click();
  await expect(renamed).toHaveCount(0, { timeout: 60_000 });
  // An external checkout is registered, then unregistered with its files kept.
  const external = join(root, "editor-external");
  await git("worktree", "add", "--quiet", "--detach", external);
  await edit.getByRole("button", { name: "Add", exact: true }).click();
  const register = page.getByRole("dialog", { name: "Add existing worktree" });
  await input(register, "Existing worktree path").fill(external);
  await register.getByRole("button", { name: "Add", exact: true }).click();
  await expect(register).toHaveCount(0);
  const outside = rows.filter({ hasText: external });
  await expect(outside.getByRole("button", { name: "Unregister" })).toHaveAttribute(
    "title",
    "Unregister this worktree (keep files)",
  );
  await outside.getByRole("button", { name: "Unregister" }).click();
  await page
    .getByRole("dialog", { name: "Unregister worktree" })
    .getByRole("button", { name: "Unregister worktree" })
    .click();
  await expect(outside).toHaveCount(0, { timeout: 60_000 });
  expect(existsSync(join(external, "README"))).toBe(true);
  await edit.getByRole("button", { name: "Save", exact: true }).click();
  await expect(edit).toHaveCount(0);
  const boards = fromBinary(BoardCatalogSchema, await (await page.request.get(base() + "/api/boards")).body()).boards;
  expect(boards.filter((board) => board.prefix === "EP").map((board) => board.id)).toEqual([(await saved())?.id]);
  // That save never opened the Instructions tab and still sent the text.
  expect((await saved())?.instructions).toBe("Speak plainly.");

  // A temporary project shows the daemon's scratch path before saving.
  await openNew(page, "~");
  await page.getByRole("menuitem", { name: "Project…" }).click();
  const temp = page.getByRole("dialog", { name: "New project" });
  await temp.getByRole("checkbox", { name: /^Temporary/ }).check();
  await input(temp, "Name").fill("Editor-Scratch");
  await expect(temp.locator("output.input")).toContainText("/tmp", { timeout: 60_000 });
  await temp.getByRole("button", { name: "Cancel" }).click();
});

test("Library dialogs save a prompt, a shell script and a file action; the file action shows its result", async ({
  page,
}) => {
  const add = async (kind: string) => {
    await openNew(page, "~");
    await page.getByRole("menuitem", { name: /^Library/ }).click();
    await page.getByRole("menuitem", { name: kind, exact: true }).click();
    return page.getByRole("dialog", { name: `New ${kind.toLowerCase()}` });
  };
  const library = async () =>
    fromBinary(LibraryReplySchema, await (await page.request.get(base() + "/api/library")).body()).library;

  // A prompt defaults to reusable text: no run location or command override.
  const prompt = await add("Prompt");
  await expect(selector(prompt, "Run using")).toHaveText(/Reusable text only/);
  await expect(selector(prompt, "Run location")).toHaveCount(0);
  await input(prompt, "Name").fill("editor-prompt");
  await input(prompt, "Prompt").fill("Say hello.");
  await prompt.getByRole("button", { name: "Save", exact: true }).click();
  await expect(prompt).toHaveCount(0);

  const shell = await add("Shell script");
  await input(shell, "Name").fill("editor-shell");
  await pick(page, shell, "Run using", "Host");
  await pick(page, shell, "Run location", "Saved project");
  await pick(page, shell, "Project workspace", project);
  await input(shell, "Command line").fill("echo editor-shell-ran");
  await shell.getByRole("button", { name: "Save", exact: true }).click();
  await expect(shell).toHaveCount(0);

  const action = await add("File action");
  await input(action, "Name").fill("editor-count");
  await pick(page, action, "After choosing the file action", "Show result");
  await input(action, "Command").fill("wc -l {{ relative_path }}");
  await action.getByRole("button", { name: "Save", exact: true }).click();
  await expect(action).toHaveCount(0);

  const items = await library();
  const item = (name: string) => items.find((entry) => entry.name === name);
  expect(item("editor-prompt")).toMatchObject({ kind: "prompt", text: "Say hello." });
  expect(item("editor-prompt")?.host).toBeFalsy();
  expect(item("editor-shell")).toMatchObject({
    kind: "shell",
    host: true,
    link: "project",
    project,
    text: "echo editor-shell-ran",
  });
  expect(item("editor-count")).toMatchObject({ kind: "fa", mode: "show_result", command: "wc -l {{ relative_path }}" });

  // Editing keeps the saved values; the file action runs from the Files menu and shows its output.
  await page
    .getByRole("navigation", { name: "Screens" })
    .getByRole("button", { name: /^Library/ })
    .click();
  const entry = page
    .getByRole("region", { name: "Library" })
    .locator(".browse-row")
    .filter({ hasText: "editor-shell" });
  await entry.click({ button: "right" });
  await page.getByRole("menuitem", { name: "Edit", exact: true }).click();
  const edit = page.getByRole("dialog", { name: "Edit 'editor-shell'" });
  await expect(input(edit, "Command line")).toHaveValue("echo editor-shell-ran");
  await expect(selector(edit, "Project workspace")).toHaveText(new RegExp(project));
  await edit.getByRole("button", { name: "Cancel" }).click();

  const files = await openAllFiles(page);
  await files
    .locator(".browse-row")
    .filter({ hasText: /^editable\.txt/ })
    .click({ button: "right" });
  await page.getByRole("menuitem", { name: /^File actions/ }).click();
  await page.getByRole("menuitem", { name: "editor-count" }).click();
  const result = page.getByRole("dialog", { name: "File action: editor-count" });
  await expect(result).toContainText("editable.txt");
  await result.getByRole("button", { name: "Close" }).last().click();
});

/**
 * Hold the first matching save until the test has seen the busy form, then fail it with a
 * daemon error. Later saves reach the daemon.
 */
async function failFirstSave(page: Page, method: string, path: string) {
  let release!: () => void;
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  let arrive!: () => void;
  const arrived = new Promise<void>((resolve) => {
    arrive = resolve;
  });
  let seen = false;
  await page.route(
    (url) => url.pathname === path,
    async (route) => {
      if (route.request().method() !== method || seen) return route.fallback();
      seen = true;
      arrive();
      await held;
      await route.fulfill({
        status: 409,
        contentType: "application/x-protobuf",
        body: Buffer.from(toBinary(ErrorSchema, create(ErrorSchema, { error: "injected save failure" }))),
      });
    },
  );
  return { arrived, release };
}

/** Dialog submission: one pending save, the form locked meanwhile, a failure kept in place for retry. */
async function expectSubmitState(
  dialog: Locator,
  save: { arrived: Promise<void>; release: () => void },
  kept: Locator,
  value: string,
) {
  const form = dialog.locator("form");
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await save.arrived;
  await expect(form).toHaveAttribute("aria-busy", "true");
  await expect(dialog.getByRole("button", { name: "Save", exact: true })).toBeDisabled();
  await expect(dialog.getByRole("button", { name: "Cancel", exact: true })).toBeDisabled();
  await expect(kept).toBeDisabled();
  save.release();
  await expect(form.locator(":scope > [role=status]")).toContainText("injected save failure");
  await expect(form).toHaveAttribute("aria-busy", "false");
  await expect(dialog.getByRole("button", { name: "Save", exact: true })).toBeEnabled();
  await expect(kept).toBeEnabled();
  await expect(kept).toHaveValue(value);
  // The keyboard is back on the button that failed, not lost with the disabled form.
  await expect(dialog.getByRole("button", { name: "Save", exact: true })).toBeFocused();
  await dialog.page().keyboard.press("Enter");
  await expect(dialog).toHaveCount(0);
}

test("a dialog keeps the keyboard through a nested dialog, a press beside it and lost focus", async ({ page }) => {
  await openNew(page, "~");
  await page.getByRole("menuitem", { name: "Project…" }).click();
  const editor = page.getByRole("dialog", { name: "New project" });
  const choose = editor.getByRole("button", { name: "Choose directory" });
  const browse = page.getByRole("dialog", { name: "Choose a directory" });

  // Closing the nested dialog returns to the button that opened it.
  await choose.click();
  await expect(browse.getByRole("textbox")).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(browse).toHaveCount(0);
  await expect(choose).toBeFocused();

  // A press on the backdrop leaves focus where it was.
  await page.mouse.click(4, 4);
  await expect(choose).toBeFocused();

  // With focus on nothing, Tab goes back in and Escape still closes the topmost dialog only.
  const blur = () => page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await blur();
  await page.keyboard.press("Tab");
  await expect(editor.locator(":focus")).toHaveCount(1);
  await choose.click();
  await expect(browse.getByRole("textbox")).toBeFocused();
  await blur();
  await page.keyboard.press("Escape");
  await expect(browse).toHaveCount(0);
  await expect(editor).toBeVisible();
  await blur();
  await page.keyboard.press("Escape");
  await expect(editor).toHaveCount(0);
});

test("agent and project editors lock while saving and keep the form after a failed save", async ({ page }) => {
  await openNew(page, "~");
  await page.getByRole("menuitem", { name: "Agent", exact: true }).click();
  await page.getByRole("menuitem", { name: /^Custom/ }).click();
  const agent = page.getByRole("dialog", { name: "New agent" });
  const starts = startRequests(page);
  await input(agent, "Name").fill("editor-submit");
  await pick(page, agent, "Project", project);
  await input(agent, "Command line override").fill("/bin/sleep 600");
  await agent.getByRole("tab", { name: "Sandbox" }).click();
  await pick(page, agent, "Network", /^Host network/);
  await agent.getByRole("tab", { name: "General" }).click();
  await expectSubmitState(
    agent,
    await failFirstSave(page, "POST", "/api/sessions"),
    input(agent, "Name"),
    "editor-submit",
  );
  // The new agent starts once, after the save that succeeded, and its terminal takes the keyboard.
  await expect(page.getByRole("textbox", { name: "Terminal input for editor-submit" })).toBeFocused();
  await expect(row(page, "editor-submit")).not.toHaveClass(/\bdown\b/);
  expect(starts).toEqual(["/api/sessions/editor-submit/start"]);
  expect(await savedSession(page, "editor-submit")).toMatchObject({ project, cmd: "/bin/sleep 600" });

  await openNew(page, "~");
  await page.getByRole("menuitem", { name: "Project…" }).click();
  const editor = page.getByRole("dialog", { name: "New project" });
  await input(editor, "Name").fill("Submit-Project");
  await editor.getByRole("checkbox", { name: /^Temporary/ }).check();
  // Save waits for the daemon to name the temporary directory.
  await expect(editor.getByText("/tmp/slopworld/Submit-Project")).toBeVisible();
  await expectSubmitState(
    editor,
    await failFirstSave(page, "POST", "/api/projects"),
    input(editor, "Name"),
    "Submit-Project",
  );
  const projects =
    fromBinary(ConfigResultSchema, await (await page.request.get(base() + "/api/config")).body()).values?.project ?? [];
  expect(projects.map(({ name }) => name)).toContain("Submit-Project");
});

test("the daemon starts a new agent that starts with it, and the client does not start it again", async ({ page }) => {
  const name = "editor-autostart";
  await openNew(page, "~");
  await page.getByRole("menuitem", { name: "Agent", exact: true }).click();
  await page.getByRole("menuitem", { name: /^Custom/ }).click();
  const dialog = page.getByRole("dialog", { name: "New agent" });
  const starts = startRequests(page);
  await input(dialog, "Name").fill(name);
  await pick(page, dialog, "Project", project);
  await input(dialog, "Command line override").fill("/bin/sleep 600");
  await dialog.getByRole("checkbox", { name: "Start with the daemon" }).check();
  await dialog.getByRole("tab", { name: "Sandbox" }).click();
  await pick(page, dialog, "Network", /^Host network/);
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByRole("textbox", { name: `Terminal input for ${name}` })).toBeFocused();
  await expect(row(page, name)).not.toHaveClass(/\bdown\b/);
  await expect(page.getByRole("dialog")).toHaveCount(0);
  expect(starts).toEqual([]);
});

for (const autostart of [false, true]) {
  const how = autostart ? "the daemon starts" : "the client starts";
  test(`a new agent that ${how} stays saved when its start is refused`, async ({ page, pageErrors }) => {
    const name = autostart ? "editor-refused-autostart" : "editor-refused";
    pageErrors.allow(/status of 4\d\d/);
    await openNew(page, "~");
    await page.getByRole("menuitem", { name: "Agent", exact: true }).click();
    await page.getByRole("menuitem", { name: /^Custom/ }).click();
    const dialog = page.getByRole("dialog", { name: "New agent" });
    await input(dialog, "Name").fill(name);
    await pick(page, dialog, "Project", project);
    await input(dialog, "Command line override").fill("no-such-agent-cli");
    if (autostart) await dialog.getByRole("checkbox", { name: "Start with the daemon" }).check();
    await dialog.getByRole("tab", { name: "Sandbox" }).click();
    await pick(page, dialog, "Network", /^Host network/);
    await dialog.getByRole("button", { name: "Save", exact: true }).click();

    // The save worked: the form is gone, so nothing invites saving the agent a second time.
    const failed = page.getByRole("dialog", { name: "Session failed to start" });
    await expect(failed).toContainText(`Could not start '${name}'`);
    await expect(dialog).toHaveCount(0);
    await failed.getByRole("button", { name: "OK" }).click();
    await expect(page.getByRole("dialog")).toHaveCount(0);
    // Its pane offers Start and Edit, and it is in the list once.
    const stopped = page.getByRole("group", { name: `${name} is stopped` });
    await expect(stopped.getByRole("button", { name: /^Start/ })).toBeEnabled();
    await expect(row(page, name)).toHaveCount(1);
    await expect(row(page, name)).toHaveClass(/\bdown\b/);
    expect(await savedSession(page, name)).toMatchObject({ project, cmd: "no-such-agent-cli", autostart });
  });
}
