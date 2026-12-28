import { fromBinary } from "@bufbuild/protobuf";
import {
  BoardEditSchema,
  DecisionAskSchema,
  DecisionSchema,
  FlowSaveSchema,
  FlowSettingsSchema,
  FlowStartSchema,
  ProjectsReplySchema,
  RunSummarySchema,
} from "../src/protocol/gen/slopworld_pb";
import { cleaned, expect, openClient, PROTOBUF, protobuf, test } from "./fixtures";

// The Inbox answers a question with items (rows ticked and written on) at phone width.

const url = () => process.env.SLOPWORLD_E2E_URL!;

test("a question's items are ticked, written on and sent with the choice", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openClient(page);

  const asked = await page.request.post(
    `${url()}/api/decisions`,
    protobuf(
      DecisionAskSchema,
      {
        project: "E2E-Checkout",
        title: "E2E clean up?",
        body: "These look unused.",
        choices: [{ key: "go", label: "Clean up", comment: "none" }],
        items: [
          { key: "logs", label: "Old logs", description: "3 GiB from last week", checked: true, input: "none" },
          { key: "cache", label: "Build cache", checked: false, input: "required" },
          { key: "tmp", label: "Temp files", checked: true, input: "optional" },
          { key: "venv", label: "Stale venv", checked: true, input: "optional" },
        ],
      },
      { "x-slop-session": "host" },
    ),
  );
  expect(asked.ok(), await asked.text()).toBe(true);
  const id = fromBinary(DecisionSchema, await asked.body()).id;
  try {
    await page.keyboard.press("F2");
    const card = page.locator(`[data-decision="${id}"]`);
    await expect(card.getByRole("heading", { name: "E2E clean up?" })).toBeVisible();
    const rows = card.locator(".inbox-item");
    await expect(rows).toHaveCount(4);
    await expect(rows.nth(0)).toContainText("3 GiB from last week");
    // A row that takes no text has no field; the others do.
    await expect(rows.nth(0).getByRole("textbox")).toHaveCount(0);
    await expect(card.getByText("3 of 4 ticked")).toBeVisible();

    // More than three rows: the All box, mixed while some are ticked, ticks then clears them.
    const all = card.getByRole("checkbox", { name: "All" });
    expect(await all.evaluate((box: HTMLInputElement) => box.indeterminate)).toBe(true);
    await all.click();
    await expect(card.getByText("4 of 4 ticked")).toBeVisible();
    await all.click();
    await expect(card.getByText("0 of 4 ticked")).toBeVisible();
    await all.click();
    await expect(card.getByText("4 of 4 ticked")).toBeVisible();

    // Ticked, the build cache needs text: the answer is held until it has some.
    await card.getByRole("button", { name: "Clean up" }).click();
    await expect(card.locator(".status-line.error")).toContainText("“Build cache” needs text");
    const cacheText = card.getByRole("textbox", { name: "Build cache: text" });
    await expect(cacheText).toBeFocused();
    await cacheText.fill("only the incremental part");
    await card.getByRole("checkbox", { name: /Stale venv/ }).uncheck();
    await card.getByRole("textbox", { name: "Temp files: text" }).fill("keep today's");
    await page.screenshot({ path: test.info().outputPath("inbox-items-phone.png"), fullPage: true });
    await card.getByRole("button", { name: "Clean up" }).click();
    await expect(card).toHaveCount(0);

    const read = await page.request.get(`${url()}/api/decisions/${id}`, {
      headers: { ...PROTOBUF, "x-slop-session": "host" },
    });
    const answer = fromBinary(DecisionSchema, await read.body()).answer!;
    expect(answer.choice).toBe("go");
    expect(answer.items.map(({ key, checked, text }) => ({ key, checked, text }))).toEqual([
      { key: "logs", checked: true, text: "" },
      { key: "cache", checked: true, text: "only the incremental part" },
      { key: "tmp", checked: true, text: "keep today's" },
      { key: "venv", checked: false, text: "" },
    ]);
  } finally {
    const host = { ...PROTOBUF, "x-slop-session": "host" };
    await cleaned(await page.request.delete(`${url()}/api/decisions/${id}`, { headers: host }), 409);
  }
});

const REPORT = `def main():
    kept = card.create(title="Kept logs", column="Backlog")
    notify.host("E2E tidied up\\n\\nRemoved **two** worktrees.", about=kept)

flow(name="E2E report", on=start(), main=main)
`;

test("a flow's notice stays in the Inbox, opens its run and leaves when dismissed", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openClient(page);
  const flow = `${url()}/api/flows/E2E-Checkout/e2e_report`;
  const host = { "x-slop-session": "host" };
  const send = async (path: string, data: ReturnType<typeof protobuf>, method = "POST") => {
    const reply = await page.request.fetch(path, { ...data, method });
    expect(reply.ok(), await reply.text()).toBe(true);
    return reply.body();
  };
  const projects = await page.request.get(`${url()}/api/projects`);
  const project = fromBinary(ProjectsReplySchema, await projects.body()).projects.find(
    ({ name }) => name === "E2E-Checkout",
  );
  const enable = { action: "enable-board", board: project!.id!, text: "E2E Board", prefix: "E2E" };
  await send(`${url()}/api/boards`, protobuf(BoardEditSchema, enable));
  const saved = { project: "E2E-Checkout", name: "e2e_report", text: REPORT };
  await send(`${url()}/api/flows`, protobuf(FlowSaveSchema, saved, host));
  try {
    await send(`${flow}/settings`, protobuf(FlowSettingsSchema, { mode: "on" }, host), "PUT");
    const started = await send(`${flow}/start`, protobuf(FlowStartSchema, { inputsJson: "{}" }, host));
    const { id } = fromBinary(RunSummarySchema, started);

    await page.keyboard.press("F2");
    const notice = page.locator(".inbox-alert", { hasText: "E2E tidied up" });
    await expect(notice.locator("strong").first()).toHaveText(`flow:e2e_report#${id}: E2E tidied up`, {
      timeout: 60_000,
    });
    await expect(notice.locator(".inbox-alert-body strong")).toHaveText("two");
    await page.reload();
    await expect(notice).toBeVisible();
    await page.screenshot({ path: test.info().outputPath("inbox-notice-phone.png"), fullPage: true });
    await notice.getByRole("button", { name: "card: Kept logs" }).click();
    await expect(page.getByRole("dialog", { name: /^Card E2E-\d+$/ })).toBeVisible();
    await page.keyboard.press("Escape");
    await page.keyboard.press("F2");
    await notice.getByRole("button", { name: /^run: / }).click();
    await expect(page.locator(".run-view, .run-side").first()).toBeVisible();

    await page.keyboard.press("F2");
    await notice.getByRole("button", { name: "Dismiss" }).click();
    await expect(notice).toHaveCount(0);
  } finally {
    await cleaned(await page.request.delete(flow, { headers: { ...PROTOBUF, ...host } }));
  }
});
