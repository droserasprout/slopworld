import { fromBinary } from "@bufbuild/protobuf";
import {
  FlowSaveSchema,
  FlowSettingsSchema,
  FlowStartSchema,
  RunDetailSchema,
  RunSummarySchema,
} from "../src/protocol/gen/slopworld_pb";
import { expect, PROTOBUF, protobuf, test } from "./fixtures";

// A run's page draws the steps of a flow whose main only hands over to a file it loads, and marks
// the way the run took there: from the run's pinned files, so a later edit does not move it.

const url = () => process.env.SLOPWORLD_E2E_URL!;
const host = { "x-slop-session": "host" };

const LIB = `def title(text):
    return text.strip()

def survey(name):
    notify.host(title(name))
    you = ask.host(title="E2E go on?", choices={"yes": "Yes", "no": "No"})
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
  await page.goto(url());
  await expect(page.locator(".status")).toHaveText("connected");
  const project = "E2E-Checkout";
  const post = async (path: string, data: ReturnType<typeof protobuf>) => {
    const reply = await page.request.post(`${url()}/api/${path}`, data);
    expect(reply.ok(), await reply.text()).toBe(true);
    return reply.body();
  };
  await post("flows", protobuf(FlowSaveSchema, { project, name: "e2e_lib", text: LIB }, host));
  await post("flows", protobuf(FlowSaveSchema, { project, name: "e2e_thin", text: THIN }, host));
  await post(`flows/${project}/e2e_thin/settings`, protobuf(FlowSettingsSchema, { mode: "on" }, host));
  const started = await post(`flows/${project}/e2e_thin/start`, protobuf(FlowStartSchema, { inputsJson: "{}" }, host));
  const { id } = fromBinary(RunSummarySchema, started);
  const headers = { ...PROTOBUF, ...host };
  try {
    const read = async () =>
      fromBinary(RunDetailSchema, await (await page.request.get(`${url()}/api/runs/${id}`, { headers })).body());
    await expect.poll(async () => (await read()).run?.status, { timeout: 20_000 }).toBe("needs_you");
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
    await page.request.post(`${url()}/api/runs/${id}/cancel`, { headers });
    for (const name of ["e2e_thin", "e2e_lib"])
      await page.request.delete(`${url()}/api/flows/${project}/${name}`, { headers });
  }
});
