import { LibraryItemSchema } from "../src/protocol/gen/slopworld_pb";
import { expect, openClient, protobuf, test } from "./fixtures";

// The Library screen: sections, search, type and project filters,
// the details pane and the row menu.

const url = () => process.env.SLOPWORLD_E2E_URL!;

test("the Library screen groups, searches, filters, details and deletes entries", async ({ page }) => {
  await openClient(page);
  const created = await page.request.post(
    `${url()}/api/library`,
    protobuf(LibraryItemSchema, {
      name: "e2e-note",
      kind: "prompt",
      link: "project",
      project: "",
      host: false,
      agentTemplate: "",
      text: "# E2E reusable text\n\n<task>\nsecond line\n</task>\n\n## Part\n\n### Detail\n\n<img src=x onerror=alert(1)>",
    }),
  );
  expect(created.ok(), await created.text()).toBe(true);

  await page
    .getByRole("navigation", { name: "Screens" })
    .getByRole("button", { name: /^Library/ })
    .click();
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

  // Selecting a reusable prompt shows its Markdown, or its source, with Edit and Copy text.
  await row("e2e-note").click();
  const details = page.getByRole("region", { name: "Details: e2e-note" });
  await expect(details.getByRole("heading", { name: "E2E reusable text" })).toBeVisible();
  await expect(details).toContainText("<task>");
  await details.getByRole("button", { name: "Source" }).click();
  await expect(details).toContainText("# E2E reusable text");
  await details.getByRole("button", { name: "Formatted" }).click();
  await expect(details).not.toContainText("# E2E reusable text");
  await expect(details.getByRole("button", { name: "Edit" })).toBeVisible();
  await expect(details.getByRole("button", { name: "Copy text" })).toBeVisible();

  // Tags are text, never elements, and a prompt's headings keep the reader's sizes.
  await expect(details).toContainText("<img src=x onerror=alert(1)>");
  await expect(details.locator("img")).toHaveCount(0);
  const size = (name: string) =>
    details
      .getByRole("heading", { name, exact: true })
      .evaluate((heading) => Number.parseFloat(getComputedStyle(heading).fontSize));
  expect(await size("E2E reusable text")).toBeGreaterThan(await size("Part"));
  expect(await size("Part")).toBeGreaterThan(await size("Detail"));

  // A changed Library keeps the open entry's nodes, and with them its scroll and selection.
  await details.getByRole("heading", { name: "Part" }).evaluate((heading) => heading.setAttribute("data-kept", ""));
  const added = await page.request.post(
    `${url()}/api/library`,
    protobuf(LibraryItemSchema, { name: "e2e-later", kind: "prompt", link: "ask", text: "Later" }),
  );
  expect(added.ok(), await added.text()).toBe(true);
  await expect(row("e2e-later")).toBeVisible();
  await page.getByRole("button", { name: "Refresh the Library data." }).click();
  await expect(details.locator("[data-kept]")).toBeVisible();

  // Another entry shows its own labelled facts.
  await row("E2E-Checkout").click();
  const project = page.getByRole("region", { name: "Details: E2E-Checkout" });
  await expect(project.getByRole("term").filter({ hasText: "Directory" })).toBeVisible();
  await expect(details).toBeHidden();

  await row("e2e-note").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Delete" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Confirm" }).click();
  await expect(row("e2e-note")).toBeHidden();
  await expect(details).toBeHidden();
});
