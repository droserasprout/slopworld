import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { expect, test, type Locator, type Page } from "@playwright/test";
import { BoardEditSchema, ProjectsReplySchema } from "../src/protocol/gen/slopworld_pb";

// The Board view (mod `BoardView`): lists and cards, inline adds, drag to move cards
// and lists, search, and the card window with its title, description, links and feed.

const url = () => process.env.SLOPWORLD_E2E_URL!;

async function enableBoard(page: Page): Promise<void> {
  const projects = await page.request.get(`${url()}/api/projects`);
  expect(projects.ok(), await projects.text()).toBe(true);
  const project = fromBinary(ProjectsReplySchema, await projects.body()).projects.find((each) => each.name === "E2E-Checkout");
  expect(project?.id).toBeTruthy();
  const enabled = await page.request.post(`${url()}/api/boards`, {
    headers: { "content-type": "application/x-protobuf" },
    data: Buffer.from(toBinary(BoardEditSchema, create(BoardEditSchema, {
      action: "enable-board", board: project!.id!, text: "E2E Board", prefix: "E2E",
    }))),
  });
  expect(enabled.ok(), await enabled.text()).toBe(true);
}

/** Drag with real pointer moves, in steps, as a person would. */
async function drag(page: Page, from: Locator, to: Locator, where: "top" | "center" = "center"): Promise<void> {
  const start = (await from.boundingBox())!;
  const end = (await to.boundingBox())!;
  await page.mouse.move(start.x + start.width / 2, start.y + Math.min(12, start.height / 2));
  await page.mouse.down();
  const y = where === "top" ? end.y + 4 : end.y + end.height / 2;
  await page.mouse.move(end.x + end.width / 2, y, { steps: 12 });
  await page.mouse.up();
}

test("the board adds, drags, searches and edits cards", async ({ page }) => {
  await page.setViewportSize({ width: 1400, height: 900 });
  await page.goto(url());
  await expect(page.locator(".status")).toHaveText("connected");
  await enableBoard(page);

  await page.keyboard.press("F10");
  const view = page.getByRole("region", { name: "Board", exact: true });
  const list = (name: string) => view.getByRole("region", { name, exact: true });
  const card = (title: string) => view.getByRole("button", { name: new RegExp(`^E2E-\\d+ ${title}$`) });
  await expect(list("Backlog")).toBeVisible();
  await expect(list("Done")).toBeVisible();

  // Add a card keeps the field open for the next one; Escape closes it.
  await list("Backlog").getByRole("button", { name: "Add a card" }).click();
  const entry = list("Backlog").getByRole("textbox", { name: "Enter a title for this card…" });
  await entry.fill("First card");
  await entry.press("Enter");
  await expect(card("First card")).toBeVisible();
  await expect(entry).toHaveValue("");
  await entry.fill("Second card");
  await entry.press("Enter");
  await expect(card("Second card")).toBeVisible();
  await entry.press("Escape");
  await expect(entry).toBeHidden();

  // Drag a card into another list.
  await drag(page, card("Second card"), list("Done"));
  await expect(list("Done").getByRole("button", { name: /Second card$/ })).toBeVisible();
  await expect(list("Backlog").getByRole("button", { name: /Second card$/ })).toBeHidden();

  // Drag a list by its header to the front.
  await drag(page, list("Done").locator(".board-list-head"), list("Backlog").locator(".board-list-head"));
  await expect(view.locator("[data-column]").first()).toHaveAttribute("aria-label", "Done");

  // Rename a list in place.
  await list("Ready").getByRole("heading", { name: "Ready" }).click();
  const rename = list("Ready").getByRole("textbox", { name: "List name" });
  await rename.fill("Up next");
  await rename.press("Enter");
  await expect(list("Up next")).toBeVisible();

  // Search narrows the cards and shows the matching count.
  await view.getByRole("searchbox", { name: "Search cards" }).fill("first");
  await expect(card("First card")).toBeVisible();
  await expect(card("Second card")).toBeHidden();
  await view.getByRole("searchbox", { name: "Search cards" }).fill("");
  await expect(card("Second card")).toBeVisible();

  // The card window edits the title, description and links, and posts to the feed.
  await card("First card").click();
  const window = page.getByRole("dialog", { name: /^Card E2E-\d+$/ });
  await expect(window).toBeVisible();
  const title = window.getByRole("textbox", { name: "Card title" });
  await title.fill("Renamed card");
  await title.press("Enter");
  await expect(card("Renamed card")).toBeVisible();

  await window.getByRole("button", { name: "Add a more detailed description…" }).click();
  await window.getByRole("textbox", { name: "Description" }).fill("Steps to reproduce");
  await window.getByRole("button", { name: "Save", exact: true }).click();
  await expect(window.getByRole("button", { name: "Steps to reproduce" })).toBeVisible();

  await window.getByRole("button", { name: "Add link" }).click();
  const value = window.getByRole("textbox", { name: "Link value" });
  await window.getByRole("button", { name: "Link kind" }).click();
  await page.getByRole("menuitemcheckbox", { name: "url", exact: true }).click();
  await value.fill("https://example.com/e2e");
  await value.press("Enter");
  await expect(window.getByRole("link", { name: "https://example.com/e2e" })).toBeVisible();

  await window.getByRole("textbox", { name: "Comment" }).fill("Looks good");
  await window.getByRole("button", { name: "Post" }).click();
  await expect(window.getByText("Looks good")).toBeVisible();

  await page.keyboard.press("Escape");
  await expect(window).toBeHidden();
  await expect(card("Renamed card").getByTitle("1 comment")).toBeVisible();
  await expect(card("Renamed card").getByTitle("1 link")).toBeVisible();

  // Delete card asks first.
  await card("Second card").click();
  await window.getByRole("button", { name: "Delete card…" }).click();
  await page.getByRole("dialog", { name: "Delete card" }).getByRole("button", { name: "Delete card" }).click();
  await expect(window).toBeHidden();
  await expect(card("Second card")).toBeHidden();
});
