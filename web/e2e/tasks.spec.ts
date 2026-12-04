import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { expect, test, type Page } from "@playwright/test";
import { CreateTaskReqSchema, SessionsReplySchema, TaskResultSchema } from "../src/protocol/gen/slopworld_pb";

// The Tasks tab (mod `TasksView`), its filters, the task reader and batch actions.

const url = () => process.env.SLOPWORLD_E2E_URL!;
const protobuf = { "content-type": "application/x-protobuf" };

async function delegate(page: Page, to: string, body: string): Promise<string> {
  const response = await page.request.post(`${url()}/api/tasks`, {
    headers: { ...protobuf, "x-slop-session": "host" }, data: Buffer.from(toBinary(CreateTaskReqSchema, create(CreateTaskReqSchema, { to, body }))),
  });
  expect(response.ok(), await response.text()).toBe(true);
  return fromBinary(TaskResultSchema, await response.body()).task!.id;
}

test("the Tasks tab lists, filters, opens, cancels and removes delegated tasks", async ({ page }) => {
  await page.goto(url());
  await expect(page.locator(".status")).toHaveText("connected");
  const sessions = fromBinary(SessionsReplySchema, await (await page.request.get(`${url()}/api/sessions`)).body()).sessions;
  // Any session other than the terminal fixture can receive host tasks.
  const other = sessions.find(({ name }) => name !== process.env.SLOPWORLD_E2E_SESSION)!.name;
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
