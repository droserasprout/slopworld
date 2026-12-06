import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import {
  CreateTaskReqSchema,
  SessionConfigSchema,
  SessionsReplySchema,
  TaskResultSchema,
  TasksReplySchema,
  UpdateTaskReqSchema,
} from "../src/protocol/gen/slopworld_pb";
import { cleaned, expect, type Page, test } from "./fixtures";

// The Tasks tab, its filters, the task reader and batch actions.

const url = () => process.env.SLOPWORLD_E2E_URL!;
const protobuf = { "content-type": "application/x-protobuf" };

async function delegate(page: Page, to: string, body: string): Promise<string> {
  const response = await page.request.post(`${url()}/api/tasks`, {
    headers: { ...protobuf, "x-slop-session": "host" },
    data: Buffer.from(toBinary(CreateTaskReqSchema, create(CreateTaskReqSchema, { to, body }))),
  });
  expect(response.ok(), await response.text()).toBe(true);
  return fromBinary(TaskResultSchema, await response.body()).task!.id;
}

test("the Tasks tab lists, filters, opens, cancels and removes delegated tasks", async ({ page }) => {
  await page.goto(url());
  await expect(page.locator(".status")).toHaveText("connected");
  // The second fixture shell receives host tasks; the first one's screen belongs to the
  // terminal specs. Naming it keeps a session another spec left behind from being picked.
  const other = process.env.SLOPWORLD_E2E_OTHER_SESSION!;
  const sessions = fromBinary(
    SessionsReplySchema,
    await (await page.request.get(`${url()}/api/sessions`)).body(),
  ).sessions;
  expect(sessions.map(({ name }) => name)).toContain(other);
  const first = await delegate(page, other, "E2E first task\nwith a second line");
  await delegate(page, other, "E2E second task");

  await page.locator(".sidebar-tabs").getByRole("button", { name: "Tasks" }).click();
  const board = page.getByRole("region", { name: "Tasks", exact: true });
  const rows = board.getByRole("option");
  const row = (text: string) => rows.filter({ hasText: text });
  await expect(row("E2E first task with a second line")).toContainText(`you -> ${other}`);
  await expect(row("E2E second task")).toContainText("queued");
  await expect(board.locator(".tasks-header")).toContainText("incoming");

  // Filter out queued work, then middle-click the filter to reset it.
  const filter = page.getByRole("button", { name: /Showing all tasks/ });
  await filter.click();
  await page.getByRole("menuitem", { name: "Status" }).click();
  await page.getByRole("menuitemcheckbox", { name: "queued" }).click();
  await page.keyboard.press("Escape");
  await expect(rows.filter({ hasText: "E2E" })).toHaveCount(0);
  await page.getByRole("button", { name: /Task filters are active/ }).click({ button: "middle" });
  await expect(row("E2E second task")).toBeVisible();

  // Click opens the reader with the body in the feed.
  await row("E2E first task").click();
  const reader = page.getByRole("region", { name: `Task ${first}` });
  await expect(reader.getByRole("heading", { name: `Task ${first}` })).toBeVisible();
  await expect(reader).toContainText(`you -> ${other} · queued`);
  await expect(reader.locator(".conversation-body")).toHaveText("E2E first task\nwith a second line");

  // Ctrl+click adds the second row; the menu cancels both, then removes both.
  await row("E2E second task").click({ modifiers: ["Control"] });
  await expect(board.locator(".tasks-header")).toContainText("2 selected");
  await row("E2E second task").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Cancel 2 selected tasks" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Confirm" }).click();
  await expect(row("E2E first task")).toContainText("canceled");
  await expect(row("E2E second task")).toContainText("canceled");
  await expect(reader).toContainText("· canceled");

  await row("E2E first task").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Remove 2 selected tasks" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Confirm" }).click();
  await expect(rows.filter({ hasText: "E2E" })).toHaveCount(0);
  await expect(reader).toContainText("This task is no longer available.");
});

test("Add › Task delegates from the dialog and the reader shows the agent's progress", async ({ page }) => {
  const agent = "delegate-target";
  const created = await page.request.post(`${url()}/api/sessions`, {
    headers: protobuf,
    data: Buffer.from(
      toBinary(
        SessionConfigSchema,
        create(SessionConfigSchema, {
          name: agent,
          project: "E2E-Checkout",
          cmd: "/bin/sleep 600",
          network: "host",
          autostart: false,
        }),
      ),
    ),
  });
  expect(created.ok(), await created.text()).toBe(true);
  try {
    await page.goto(url());
    await expect(page.locator(".status")).toHaveText("connected");

    // Delegate task: eligible agents only, Delegate disabled until both are set.
    await page.getByRole("button", { name: "Add", exact: true }).click();
    await page.getByRole("menuitem", { name: "Task", exact: true }).click();
    const dialog = page.getByRole("dialog", { name: "Delegate task" });
    const send = dialog.getByRole("button", { name: "Delegate" });
    await expect(send).toBeDisabled();
    const pick = dialog.getByRole("button", { name: "Agent", exact: true });
    await expect(pick).toHaveText("Select an agent");
    await pick.click();
    // Host shells cannot receive tasks.
    await expect(page.getByRole("menuitemcheckbox", { name: /^E2E-Shell/ })).toHaveCount(0);
    await page.getByRole("menuitemcheckbox", { name: `${agent} · E2E-Checkout` }).click();
    await expect(send).toBeDisabled();
    await dialog.getByRole("textbox").fill("E2E delegated from the dialog");
    await send.click();
    await expect(dialog).toHaveCount(0);

    await page.locator(".sidebar-tabs").getByRole("button", { name: "Tasks" }).click();
    const board = page.getByRole("region", { name: "Tasks", exact: true });
    const row = board.getByRole("option").filter({ hasText: "E2E delegated from the dialog" });
    await expect(row).toContainText(`you -> ${agent}`);
    const tasks = fromBinary(
      TasksReplySchema,
      await (
        await page.request.get(`${url()}/api/tasks`, {
          headers: { "x-slop-session": "host" },
        })
      ).body(),
    ).tasks;
    const id = tasks.find((task) => task.body === "E2E delegated from the dialog")!.id;

    // The agent reports progress; the conversation reader shows it with the agent as sender.
    for (const [status, note] of [
      ["accepted", undefined],
      ["working", "E2E working on it"],
    ] as const) {
      const update = await page.request.post(`${url()}/api/tasks/${id}`, {
        headers: { ...protobuf, "x-slop-session": agent },
        data: Buffer.from(toBinary(UpdateTaskReqSchema, create(UpdateTaskReqSchema, { status, note }))),
      });
      expect(update.ok(), await update.text()).toBe(true);
    }
    // Task records have no push event; the client polls every 10 s, Refresh reads them now.
    await page.getByRole("button", { name: "Refresh the task list." }).click();
    await expect(row).toContainText("working");
    await row.click();
    const reader = page.getByRole("region", { name: `Task ${id}` });
    const entry = reader.locator(".conversation-message").filter({ hasText: "E2E working on it" });
    await expect(entry.locator(".conversation-header")).toContainText(`working  ·  ${agent}`);
    await expect(entry.locator(".conversation-header span[title]").last()).toHaveAttribute("title", /\d/);
    // The sender opens the agent's terminal.
    await entry.getByRole("button", { name: agent, exact: true }).click();
    await expect(page.getByRole("group", { name: `${agent} is stopped` })).toBeVisible();
    await expect(page.locator(`.node-tree [data-session="${agent}"]`)).toHaveAttribute("aria-selected", "true");
  } finally {
    await cleaned(await page.request.delete(`${url()}/api/sessions/${agent}`));
  }
});
