// The entire fixture runs on this file's private daemon and tmux socket.
import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import {
  ClientPreferencesSchema,
  ClientPreferencesUpdateSchema,
  ErrorSchema,
  SaveTemplateRequestSchema,
  SessionConfigSchema,
  SpawnWorkerReqSchema,
  StoredStatesSchema,
} from "../src/protocol/gen/slopworld_pb";
import {
  cleaned,
  expect,
  openClient,
  type Page,
  PROTOBUF,
  protobuf,
  removeSession,
  removeTemplate,
  test,
} from "./fixtures";

const base = () => process.env.SLOPWORLD_E2E_URL!;
const project = "E2E-Checkout";
const name = "parity-lead";
const worker = "parity-worker";
const template = "parity-shell";
const row = (page: Page, session: string) => page.locator(`.node-tree [data-session="${session}"]`);

async function post(page: Page, path: string, bytes: Uint8Array, caller?: string) {
  const response = await page.request.post(base() + "/api/" + path, {
    headers: { ...PROTOBUF, ...(caller ? { "x-slop-session": caller } : {}) },
    data: Buffer.from(bytes),
  });
  if (!response.ok())
    throw new Error(`${path}: ${response.status()} ${fromBinary(ErrorSchema, await response.body()).error}`);
}

async function palette(page: Page, title: string) {
  await page.keyboard.press("Control+Backquote");
  const dialog = page.getByRole("dialog", { name: "Command palette" });
  await dialog.getByRole("textbox").fill(title);
  await dialog.getByText(title, { exact: true }).click();
  return dialog;
}

test("Agents groups and filters workers, runs session actions, and trashes a duplicate", async ({
  page,
  request,
}, testInfo) => {
  try {
    await post(
      page,
      "sessions",
      toBinary(
        SessionConfigSchema,
        create(SessionConfigSchema, {
          name,
          project,
          cmd: "/bin/sleep 600",
          network: "host",
          autostart: false,
          permissions: { spawn: "project" },
        }),
      ),
    );
    await post(
      page,
      "templates",
      toBinary(SaveTemplateRequestSchema, create(SaveTemplateRequestSchema, { name: template, source: name })),
    );
    await post(
      page,
      "workers",
      toBinary(
        SpawnWorkerReqSchema,
        create(SpawnWorkerReqSchema, {
          name: worker,
          project,
          template,
          body: "Agents sidebar fixture",
          durable: false,
        }),
      ),
      name,
    );
    await openClient(page);
    await page.keyboard.press("F1");
    const tree = page.getByRole("tree", { name: "Agents" });
    const lead = row(page, name);
    const child = row(page, worker);
    const head = tree.locator(".tree-head").filter({ hasText: project });
    await expect(head).toBeVisible();
    await head.click({ button: "right" });
    await expect(page.getByRole("menuitem")).toHaveText([
      "Terminal (host)",
      "Spawn worker",
      "Edit",
      "Duplicate",
      "Delete (1 configured session)",
    ]);
    await expect(page.getByRole("menuitem", { name: /Delete/ })).toBeDisabled();
    await page.keyboard.press("Escape");
    await expect(lead).toHaveClass(/down/);
    // The worker is one line of its agent's row until that is opened.
    await expect(child).toHaveCount(0);
    await lead.getByRole("button", { name: /^1 worker · / }).click();
    await expect(child).toHaveAttribute("aria-level", "3");
    await expect(lead.locator("+ li")).toHaveAttribute("data-session", worker);
    await head.click();
    await expect(child).toHaveCount(0);
    await head.click();
    const filter = page.getByRole("button", { name: /^Filter agents by status/ });
    await filter.click();
    await page.getByRole("menuitemcheckbox", { name: "Down" }).click();
    await expect(lead).toHaveCount(0);
    await expect(child).toHaveAttribute("aria-level", "2");
    await page.keyboard.press("Escape");
    await filter.click({ button: "middle" });
    await expect(child).toHaveAttribute("aria-level", "3");
    await page.screenshot({ path: testInfo.outputPath("agents.png") });

    const menu = page.getByRole("menu");
    await lead.hover();
    await lead.getByRole("button", { name: `Actions for ${name}` }).click();
    await expect(menu.locator(".menu-label")).toHaveText([
      "Start",
      "Terminal",
      "Spawn worker",
      "Shell",
      "Edit label",
      "Edit",
      "Duplicate",
      "Storage",
      "Remove",
    ]);
    // The keys shown are the list's own; an unbound or unavailable one is not.
    await expect(menu.locator(".key-chip")).toHaveText(["S", "L", "E", "D", "Del"]);
    await expect(menu.getByRole("menuitem", { name: "Terminal" })).toBeDisabled();
    await page.screenshot({ path: testInfo.outputPath("agent-menu.png") });
    await menu.getByRole("menuitem", { name: "Start", exact: true }).click();
    await expect(lead).not.toHaveClass(/\bdown\b/);

    const pick = await palette(page, "Agent: Open Terminal");
    await pick.getByText(new RegExp(name)).click();
    await expect(page.getByRole("textbox", { name: `Terminal input for ${name}` })).toBeFocused();
    await lead.click({ button: "right" });
    await expect(menu.getByRole("menuitem", { name: "Remove" })).toBeEnabled();
    await menu.getByRole("menuitem", { name: "Stop" }).click();
    await expect(lead).toHaveClass(/\bdown\b/);
    await lead.click({ button: "right" });
    await expect(menu).toBeVisible();
    await page.keyboard.press("l");
    const label = page.getByRole("dialog", { name: "Change session label" });
    await label.getByRole("textbox").fill("x".repeat(61));
    await expect(label.getByRole("button", { name: "Save" })).toBeDisabled();
    await label.getByRole("textbox").fill("  Release review  ");
    await label.getByRole("button", { name: "Save" }).click();
    await expect(lead.locator(".tree-summary")).toHaveText("Release review");
    // The palette finds the agent by its label too. The list may show it before the dialog closes.
    await expect(label).toBeHidden();
    await page.keyboard.press("Control+Backquote");
    const box = page.getByRole("dialog", { name: "Command palette" });
    await box.getByRole("textbox").fill("@release rev");
    await expect(box.locator(".palette-title")).toHaveText([name]);
    await page.keyboard.press("Escape");
    await lead.click({ button: "right" });
    await menu.getByRole("menuitem", { name: "Duplicate" }).click();
    const copy = page.getByRole("dialog", { name: `Copy of '${name}'` });
    await copy.getByRole("button", { name: "Save", exact: true }).click();
    const duplicate = row(page, name + "-2");
    // Saving a copy starts it, and a private home exists after the first launch.
    await expect(duplicate).toBeVisible();
    await expect(duplicate).not.toHaveClass(/\bdown\b/);
    await expect(page.getByRole("textbox", { name: `Terminal input for ${name}-2` })).toBeFocused();
    await duplicate.click({ button: "right" });
    await menu.getByRole("menuitem", { name: "Stop" }).click();
    await expect(duplicate).toHaveClass(/\bdown\b/);
    await duplicate.click({ button: "right" });
    await menu.getByRole("menuitem", { name: "Remove" }).click();
    await page.getByRole("dialog").getByRole("button", { name: "Delete agent" }).click();
    await expect(duplicate).toHaveCount(0);
    const inventory = await page.request.get(base() + "/api/state?sizes=false");
    expect(
      fromBinary(StoredStatesSchema, await inventory.body()).entries.some(
        (e) => e.kind === "trash" && e.session === name + "-2",
      ),
    ).toBe(true);
    await lead.click({ button: "right" });
    await menu.getByRole("menuitem", { name: "Edit label" }).click();
    await label.getByRole("button", { name: "Remove" }).click();
    await expect(lead.locator(".tree-summary")).toBeEmpty();
    await lead.click({ button: "right" });
    await menu.getByRole("menuitem", { name: "Storage" }).click();
    await expect(page.locator(".storage-selected")).toHaveText(name);
    await lead.click({ button: "right" });
    await menu.getByRole("menuitem", { name: "Shell" }).click();
    const shell = tree.locator(".role-errand").filter({ hasNotText: "E2E-" });
    await expect(shell).toHaveCount(1);
    await expect(
      page.getByRole("textbox", { name: `Terminal input for ${await shell.getAttribute("data-session")}` }),
    ).toBeFocused();
    await shell.click({ button: "right" });
    await menu.getByRole("menuitem", { name: "Stop" }).click();
    await expect(shell).toHaveCount(0);
    const reset = await palette(page, "Agent: Reset private state");
    await reset.getByText(new RegExp(name)).click();
    await page.getByRole("dialog").getByRole("button", { name: "Reset private state" }).click();
    await expect(page.getByRole("dialog")).toHaveCount(0);
  } finally {
    // Release this device's saved filter and folds. The settings import test shares
    // the daemon and exercises its first-run eligibility.
    const device = await page
      .evaluate(() => JSON.parse(localStorage.getItem("slopworld.preferences.v1.device") ?? "null"))
      .catch(() => null);
    await page.close();
    if (device) {
      const path = base() + "/api/client/preferences/" + encodeURIComponent(device);
      await expect
        .poll(async () => {
          const previous = fromBinary(ClientPreferencesSchema, await (await request.get(path)).body());
          return (
            await request.put(
              path,
              protobuf(ClientPreferencesUpdateSchema, {
                expectedRevision: previous.revision,
                deviceJson: "{}",
              }),
            )
          ).status();
        })
        .toBe(200);
    }
    for (const session of [worker, name + "-2", name]) {
      await removeSession(request, session);
    }
    await removeTemplate(request, template);
  }
});

test("Resume lists supported agents and reports missing conversation history", async ({ page }) => {
  const providers = ["codex", "claude", "pi"];
  await openClient(page);
  const empty = await palette(page, "Agent: Resume");
  await expect(empty.locator(".palette-item.disabled")).toHaveText("(no agents available to resume)");
  // Escape leaves the level for the command list, then closes the palette.
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");
  await expect(empty).toBeHidden();
  try {
    for (const provider of providers) {
      const session = "history-" + provider;
      await post(
        page,
        "sessions",
        toBinary(
          SessionConfigSchema,
          create(SessionConfigSchema, {
            name: session,
            project,
            cmd: provider,
            autostart: false,
          }),
        ),
      );
      if (provider === providers[0]) await page.getByRole("treeitem", { name: /^Stopped/ }).click();
      await expect(row(page, session)).toBeVisible();
      const list = await palette(page, "Agent: Resume");
      await list.getByText(new RegExp(session)).click();
      const alert = page.getByRole("dialog", { name: "Session failed to start" });
      await expect(alert).toContainText(`No supported saved conversation found for ${session}`);
      await alert.getByRole("button", { name: "OK" }).click();
      await expect(row(page, session)).toHaveClass(/down/);
    }
  } finally {
    for (const provider of providers) {
      await cleaned(await page.request.delete(base() + "/api/sessions/history-" + provider));
    }
  }
});

test("an agent that stops under its open terminal shows Agent is stopped with its actions", async ({ page }) => {
  const agent = "stopped-probe";
  const other = "stopped-probe-other";
  await post(
    page,
    "sessions",
    toBinary(
      SessionConfigSchema,
      create(SessionConfigSchema, {
        name: agent,
        project,
        cmd: "/bin/sleep 600",
        network: "host",
        autostart: false,
      }),
    ),
  );
  try {
    await post(page, `sessions/${agent}/start`, new Uint8Array());
    await openClient(page);
    await row(page, agent).click();
    await expect(page.getByRole("textbox", { name: `Terminal input for ${agent}` })).toBeVisible();

    await post(page, `sessions/${agent}/stop`, new Uint8Array());
    // A stopped session: the dead screen gives way to the session's own actions.
    const grid = page.getByRole("group", { name: `${agent} is stopped` });
    await expect(grid).toContainText("Agent is stopped");
    await expect(grid.getByRole("button", { name: /^Start/ })).toBeEnabled();
    // Another session's change publishes the whole list again; the focused button survives it.
    await grid.getByRole("button", { name: /^Label/ }).focus();
    const config = { name: other, project, cmd: "/bin/sleep 600", network: "host", autostart: false };
    await post(page, "sessions", toBinary(SessionConfigSchema, create(SessionConfigSchema, config)));
    await expect(page.getByRole("treeitem", { name: "Stopped 1" })).toBeVisible();
    await expect(grid.getByRole("button", { name: /^Label/ })).toBeFocused();
    await grid.getByRole("button", { name: /^Start/ }).click();
    await expect(grid).toBeHidden();
    await expect(page.getByRole("textbox", { name: `Terminal input for ${agent}` })).toBeVisible();
  } finally {
    await cleaned(
      await page.request.post(`${base()}/api/sessions/${agent}/stop`, {
        headers: PROTOBUF,
      }),
      409,
    );
    await cleaned(await page.request.delete(`${base()}/api/sessions/${agent}`));
    await removeSession(page.request, other);
  }
});
