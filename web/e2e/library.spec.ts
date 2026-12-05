import { create, toBinary } from "@bufbuild/protobuf";
import { expect, test } from "@playwright/test";
import { LibraryItemSchema } from "../src/protocol/gen/slopworld_pb";

// The Library tab: sections, search, type and project filters,
// the details pane and the row menu.

const url = () => process.env.SLOPWORLD_E2E_URL!;

test("the Library tab groups, searches, filters, details and deletes entries", async ({ page }) => {
  await page.goto(url());
  await expect(page.locator(".status")).toHaveText("connected");
  const created = await page.request.post(`${url()}/api/library`, {
    headers: { "content-type": "application/x-protobuf" },
    data: Buffer.from(
      toBinary(
        LibraryItemSchema,
        create(LibraryItemSchema, {
          name: "e2e-note",
          kind: "prompt",
          link: "project",
          project: "",
          host: false,
          agentTemplate: "",
          text: "E2E reusable text\nsecond line",
        }),
      ),
    ),
  });
  expect(created.ok(), await created.text()).toBe(true);

  await page.locator(".sidebar-tabs").getByRole("button", { name: "Library" }).click();
  const library = page.getByRole("region", { name: "Library", exact: true });
  const entries = library.getByRole("tree", { name: "Library entries" });
  const heading = (name: string) =>
    entries.locator(".browse-heading").filter({ has: page.locator(".browse-label", { hasText: name }) });
  const row = (name: string) => entries.getByRole("treeitem", { name, exact: true });

  await expect(heading("Prompts")).toBeVisible();
  await expect(row("e2e-note")).toBeVisible();
  await expect(row("E2E-Checkout")).toBeVisible();

  // Search matches content; clearing it brings catalog rows back.
  await library.getByRole("searchbox", { name: "Search library" }).fill("reusable");
  await expect(row("e2e-note")).toBeVisible();
  await expect(row("E2E-Checkout")).toBeHidden();
  await library.getByRole("searchbox", { name: "Search library" }).fill("");
  await expect(row("E2E-Checkout")).toBeVisible();

  // Headings fold.
  await heading("Projects").click();
  await expect(row("E2E-Checkout")).toBeHidden();
  await heading("Projects").click();

  // The Library's own project filter hides project rows, and middle-click resets it.
  await page.getByRole("button", { name: /Library shows every project/ }).click();
  await page.getByRole("menuitemcheckbox", { name: "E2E-Checkout" }).click();
  await page.keyboard.press("Escape");
  await expect(row("E2E-Checkout")).toBeHidden();
  await expect(row("e2e-note")).toBeVisible();
  await page.getByRole("button", { name: /Showing .* in Library/ }).click({ button: "middle" });
  await expect(row("E2E-Checkout")).toBeVisible();

  // Selecting a reusable prompt shows its details with Edit and Copy text.
  await row("e2e-note").click();
  const details = page.getByRole("region", { name: "Details: e2e-note" });
  await expect(details).toContainText("E2E reusable text ...");
  await expect(details.getByRole("button", { name: "Edit" })).toBeVisible();
  await expect(details.getByRole("button", { name: "Copy text" })).toBeVisible();

  await row("e2e-note").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Delete" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Confirm" }).click();
  await expect(row("e2e-note")).toBeHidden();
  await expect(details).toBeHidden();
});
