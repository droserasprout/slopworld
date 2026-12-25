import { execFile } from "node:child_process";
import { dirname } from "node:path";
import { promisify } from "node:util";
import { fromBinary } from "@bufbuild/protobuf";
import {
  FlowSaveSchema,
  FlowSettingsSchema,
  FlowStartSchema,
  RunActionSchema,
  RunDetailSchema,
  RunSummarySchema,
  WorktreesReplySchema,
} from "../src/protocol/gen/slopworld_pb";
import { cleaned, expect, openClient, PROTOBUF, protobuf, test } from "./fixtures";

// A run's page draws the steps of a flow whose main only hands over to a file it loads, and marks
// the way the run took there: from the run's pinned files, so a later edit does not move it.

const url = () => process.env.SLOPWORLD_E2E_URL!;
const host = { "x-slop-session": "host" };

const LIB = `def title(text: str) -> str:
    return text.strip()

def survey(name: str):
    notify.host(title(name))
    you = ask.host(title="E2E go on?", text="Pick one", choices={"yes": "Yes", "no": "No"})
    if you.choice == "no":
        return "stopped"
    notify.host("going on")
    return "done"
`;

const THIN = `load("e2e_lib.star", "survey")

def thin():
    return survey(
        name="E2E thin",
    )

flow(name="E2E thin", description="Hands over", on=start(), main=thin)
`;

test("a run inside a loaded file is drawn and marked there", async ({ page }) => {
  await openClient(page);
  const project = "E2E-Checkout";
  const post = async (path: string, data: ReturnType<typeof protobuf>, method = "POST") => {
    const reply = await page.request.fetch(`${url()}/api/${path}`, { ...data, method });
    expect(reply.ok(), await reply.text()).toBe(true);
    return reply.body();
  };
  await post("flows", protobuf(FlowSaveSchema, { project, name: "e2e_lib", text: LIB }, host));
  await post("flows", protobuf(FlowSaveSchema, { project, name: "e2e_thin", text: THIN }, host));
  await post(`flows/${project}/e2e_thin/settings`, protobuf(FlowSettingsSchema, { mode: "on" }, host), "PUT");
  const started = await post(`flows/${project}/e2e_thin/start`, protobuf(FlowStartSchema, { inputsJson: "{}" }, host));
  const { id } = fromBinary(RunSummarySchema, started);
  const headers = { ...PROTOBUF, ...host };
  try {
    const read = async () =>
      fromBinary(RunDetailSchema, await (await page.request.get(`${url()}/api/runs/${id}`, { headers })).body());
    await expect.poll(async () => (await read()).run?.status, { timeout: 60_000 }).toBe("needs_you");
    expect((await read()).calls.map(({ name, path, line }) => [name, path, line])).toEqual([
      ["notify.host", "e2e_lib.star", 5],
      ["ask.host", "e2e_lib.star", 6],
    ]);

    await page.keyboard.press("F7");
    await page.locator(".flows-row", { hasText: "E2E thin" }).click();
    await page.locator(".flow-runs").getByText(id).first().click();
    const diagram = page.locator(".run-side .flow-diagram");
    // It opens on the function that does the work; the text helper is no step.
    await expect(diagram.locator(".flow-function")).toHaveText(["thin", "survey"]);
    await expect(diagram.locator(".flow-function.active")).toHaveText("survey");
    await expect(diagram.locator(".flow-diagram-node.kind-call.taken")).toHaveText(/notify\.host/);
    await expect(diagram.locator(".flow-diagram-node.at")).toContainText("ask.host");
    await page.screenshot({ path: test.info().outputPath("run-survey.png") });

    // A step opens its line in the loaded file.
    await diagram.locator(".flow-diagram-node.at").click();
    await expect(page.locator(".run-side .run-source .current")).toContainText("you = ask.host(");
    await page.screenshot({ path: test.info().outputPath("run-source.png") });

    await diagram.locator(".flow-function", { hasText: "thin" }).click();
    await expect(diagram.locator(".flow-diagram-node.at")).toContainText("survey ›");
    await expect(diagram.locator(".flow-diagram-node.kind-return")).toContainText("return survey(…)");
    await page.screenshot({ path: test.info().outputPath("run-main.png") });
  } finally {
    await post(`runs/${id}`, protobuf(RunActionSchema, { action: "cancel" }, host));
    for (const name of ["e2e_thin", "e2e_lib"])
      await cleaned(await page.request.delete(`${url()}/api/flows/${project}/${name}`, { headers }));
  }
});

const ASKING = `def main(how: str):
    if how == "fail":
        fail("told to fail")
    ask.host(title="E2E menus go on?", text="Pick one", choices={"yes": "Yes", "no": "No"})

flow(name="E2E menus", on=start(), inputs={"how": param.string()}, main=main)
`;

test("runs are cancelled, removed and cleared, and the flow deleted, from their menus", async ({ page }) => {
  await openClient(page);
  const project = "E2E-Checkout";
  const name = "e2e_menus";
  const headers = { ...PROTOBUF, ...host };
  const post = async (path: string, data: ReturnType<typeof protobuf>, method = "POST") => {
    const reply = await page.request.fetch(`${url()}/api/${path}`, { ...data, method });
    expect(reply.ok(), await reply.text()).toBe(true);
    return reply.body();
  };
  const status = async (id: string) => {
    const reply = await page.request.get(`${url()}/api/runs/${id}`, { headers });
    return reply.ok() ? fromBinary(RunDetailSchema, await reply.body()).run?.status : `HTTP ${reply.status()}`;
  };
  const start = async (how: string, reaches: string) => {
    const body = protobuf(FlowStartSchema, { inputsJson: JSON.stringify({ how }) }, host);
    const { id } = fromBinary(RunSummarySchema, await post(`flows/${project}/${name}/start`, body));
    await expect.poll(() => status(id), { timeout: 60_000 }).toBe(reaches);
    return id;
  };
  await post("flows", protobuf(FlowSaveSchema, { project, name, text: ASKING }, host));
  await post(`flows/${project}/${name}/settings`, protobuf(FlowSettingsSchema, { mode: "on" }, host), "PUT");
  const failed = await start("fail", "failed");
  const live = await start("ask", "needs_you");

  const menu = page.getByRole("menu");
  const item = (label: string | RegExp) => menu.getByRole("menuitem", { name: label, exact: true });
  const dialog = page.getByRole("dialog");
  const flows = page.locator(".flows-view");
  const row = (id: string) => page.locator(".run-item:visible", { hasText: `#${id}` });
  const flowRow = flows.locator(".flows-row", { hasText: "E2E menus" });
  try {
    await page.keyboard.press("F7");
    // A flow with a live run cannot be deleted. The menu knows the count its row shows, read
    // apart from the runs.
    await expect(row(live)).toBeVisible();
    await expect(flowRow).toContainText("1 live");
    await flowRow.click({ button: "right" });
    await expect(item("Delete flow")).toBeDisabled();
    await page.screenshot({ path: test.info().outputPath("flow-menu.png") });
    await page.keyboard.press("Escape");

    // The keyboard's menu key opens a run's menu too.
    await row(live).locator(".run-item-main").focus();
    await page.keyboard.press("Shift+F10");
    await expect(item("Decide")).toBeVisible();
    await page.screenshot({ path: test.info().outputPath("run-menu.png") });
    await item("Cancel run").click();
    await dialog.getByRole("button", { name: "Confirm" }).click();
    await expect.poll(() => status(live)).toBe("cancelled");
    await expect(row(live)).toHaveClass(/status-cancelled/);

    // Clear takes the cancelled run and leaves the failed one.
    await flowRow.click();
    const runs = page.locator(".flow-runs");
    await runs.getByRole("button", { name: "Clear", exact: true }).click();
    await expect(dialog).toContainText(`Remove 1 run of ${name}?`);
    await page.screenshot({ path: test.info().outputPath("clear.png") });
    await dialog.getByRole("button", { name: "Clear runs" }).click();
    await expect(dialog).toBeHidden();
    await expect(row(live)).toHaveCount(0);
    expect(await status(live)).toBe("HTTP 404");
    await expect(row(failed)).toBeVisible();
    await expect(runs.getByRole("button", { name: "Clear", exact: true })).toHaveCount(0);

    // An ended run's page has the menu; removing the run closes the page.
    await row(failed).locator(".run-item-main").click();
    await page.locator(".run-view:visible").getByRole("button", { name: "Run actions" }).click();
    await item("Remove run").click();
    await dialog.getByRole("button", { name: "Remove run" }).click();
    await expect(page.locator(".run-view:visible")).toHaveCount(0);
    expect(await status(failed)).toBe("HTTP 404");

    // The flow's page is still open on its overview: "Open source" switches it.
    await page.keyboard.press("F7");
    await flowRow.click({ button: "right" });
    await item("Open source").click();
    await expect(page.locator(".flow-tab.active:visible")).toHaveText(/^Source/);

    await page.keyboard.press("F7");
    await flowRow.click({ button: "right" });
    await item("Delete flow").click();
    await expect(dialog).toContainText(`Delete flow ${name} of ${project} and its tests?`);
    await dialog.getByRole("button", { name: "Delete flow" }).click();
    await expect(flowRow).toHaveCount(0);
    const gone = await page.request.get(`${url()}/api/flows/${project}/${name}`, { headers });
    expect(gone.status()).toBe(404);
  } finally {
    await cleaned(
      await page.request.post(`${url()}/api/runs/${live}`, protobuf(RunActionSchema, { action: "cancel" }, host)),
      409,
    );
    await cleaned(await page.request.delete(`${url()}/api/flows/${project}/${name}`, { headers }));
  }
});

const run = promisify(execFile);

const HUNT = `def hunt(worktree):
    return worktree.name

flow(
    name="E2E hunt",
    description="Needs a worktree",
    on=start(),
    inputs={"worktree": param.worktree()},
    main=hunt,
)
`;

test("a flow started on a new worktree without a name calls it after the flow", async ({ page }) => {
  // A worktree starts from a commit, and the fixture checkout has none.
  const identity = ["-c", "user.name=E2E", "-c", "user.email=e2e@example.invalid", "-c", "commit.gpgsign=false"];
  const checkout = dirname(process.env.SLOPWORLD_E2E_EDIT_FILE!);
  await run("git", ["-C", checkout, ...identity, "commit", "--quiet", "--allow-empty", "-m", "Start"]);
  await openClient(page);
  const project = "E2E-Checkout";
  const headers = { ...PROTOBUF, ...host };
  const trees = async () => {
    const reply = await page.request.get(`${url()}/api/worktrees?project=${project}`, { headers });
    expect(reply.ok(), await reply.text()).toBe(true);
    return fromBinary(WorktreesReplySchema, await reply.body()).worktrees.filter(({ name }) =>
      name.startsWith("e2e-hunt"),
    );
  };
  const post = async (path: string, data: ReturnType<typeof protobuf>, method = "POST") => {
    const reply = await page.request.fetch(`${url()}/api/${path}`, { ...data, method });
    expect(reply.ok(), await reply.text()).toBe(true);
  };
  await post("flows", protobuf(FlowSaveSchema, { project, name: "e2e-hunt", text: HUNT }, host));
  await post(`flows/${project}/e2e-hunt/settings`, protobuf(FlowSettingsSchema, { mode: "on" }, host), "PUT");
  try {
    for (const names of [["e2e-hunt"], ["e2e-hunt", "e2e-hunt-2"]]) {
      await page.keyboard.press("F7");
      await page.locator(".flows-row", { hasText: "E2E hunt" }).first().click();
      await page.getByRole("button", { name: "Start", exact: true }).click();
      const dialog = page.getByRole("dialog", { name: "Start E2E hunt" });
      await dialog.getByLabel("worktree", { exact: true }).click();
      await page.getByRole("menuitemcheckbox", { name: "Create a worktree" }).click();
      await expect(dialog).toContainText("Left empty: e2e-hunt, numbered when that is taken.");
      await page.screenshot({ path: test.info().outputPath("start-dialog.png") });
      await dialog.getByRole("button", { name: "Start", exact: true }).click();
      await expect.poll(async () => (await trees()).map(({ name }) => name).sort()).toEqual(names);
      await expect(dialog).toBeHidden();
    }
  } finally {
    for (const { id } of await trees())
      await cleaned(await page.request.delete(`${url()}/api/worktrees/${id}?project=${project}`, { headers }));
    await cleaned(await page.request.delete(`${url()}/api/flows/${project}/e2e-hunt`, { headers }));
  }
});
