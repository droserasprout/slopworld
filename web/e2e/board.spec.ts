import { fromBinary } from "@bufbuild/protobuf";
import { BoardEditSchema, ProjectsReplySchema } from "../src/protocol/gen/slopworld_pb";
import { type APIRequestContext, cleaned, expect, type Locator, type Page, protobuf, test } from "./fixtures";

// The Board view: lists and cards, inline adds, drag to move cards
// and lists, search, and the card window with its title, description, links and feed.

const url = () => process.env.SLOPWORLD_E2E_URL!;

async function setBoard(request: APIRequestContext, action: "enable-board" | "disable-board"): Promise<void> {
  const projects = await request.get(`${url()}/api/projects`);
  expect(projects.ok(), await projects.text()).toBe(true);
  const project = fromBinary(ProjectsReplySchema, await projects.body()).projects.find(
    (each) => each.name === "E2E-Checkout",
  );
  expect(project?.id).toBeTruthy();
  const edited = await request.post(
    `${url()}/api/boards`,
    protobuf(BoardEditSchema, {
      action,
      board: project!.id!,
      ...(action === "enable-board" ? { text: "E2E Board", prefix: "E2E" } : {}),
    }),
  );
  expect(edited.ok(), await edited.text()).toBe(true);
}

const enableBoard = (page: Page) => setBoard(page.request, "enable-board");

// A new board has six lists; a drag needs both of its ends on screen.
const WIDE = { width: 2200, height: 900 };

// Each test starts without a board; disabling keeps its cards.
test.afterEach(({ request }) => setBoard(request, "disable-board"));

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

test("a right-click on a card offers the card window's actions", async ({ page }) => {
  await page.setViewportSize(WIDE);
  await page.goto(url());
  await expect(page.locator(".status")).toHaveText("connected");
  await enableBoard(page);

  await page.keyboard.press("F10");
  const view = page.getByRole("region", { name: "Board", exact: true });
  const list = (name: string) => view.getByRole("region", { name, exact: true });
  const card = (title: string) => view.getByRole("button", { name: new RegExp(`^E2E-\\d+ ${title}$`) });
  const window = page.getByRole("dialog", { name: /^Card E2E-\d+$/ });
  const item = (name: string) => page.getByRole("menuitem", { name, exact: true });
  const choice = (name: string) => page.getByRole("menuitemcheckbox", { name, exact: true });

  await list("Backlog").getByRole("button", { name: "Add a card" }).click();
  const entry = list("Backlog").getByRole("textbox", { name: "Enter a title for this card…" });
  await entry.fill("Menu card");
  await entry.press("Enter");
  await entry.press("Escape");
  await expect(card("Menu card")).toBeVisible();

  // The menu opens without opening the card, and Escape leaves the card as it was.
  await card("Menu card").click({ button: "right" });
  await expect(item("Open card")).toBeVisible();
  await expect(item("Spawn worker")).toBeVisible();
  await expect(window).toBeHidden();
  await page.keyboard.press("Escape");
  await expect(item("Open card")).toBeHidden();

  // Move to list ticks the current list and moves the card to the picked one.
  await card("Menu card").click({ button: "right" });
  await item("Move to list").click();
  await expect(choice("Backlog")).toHaveAttribute("aria-checked", "true");
  await choice("Done").click();
  await expect(list("Done").getByRole("button", { name: /Menu card$/ })).toBeVisible();
  await expect(list("Backlog").getByRole("button", { name: /Menu card$/ })).toBeHidden();

  // Assignee and priority show on the tile.
  await card("Menu card").click({ button: "right" });
  await item("Assign to").click();
  await choice("You").click();
  await expect(card("Menu card").getByTitle("Assigned to You")).toBeVisible();
  await card("Menu card").click({ button: "right" });
  await item("Priority").click();
  await choice("Urgent").click();
  await expect(card("Menu card").getByTitle("Urgent priority")).toBeVisible();

  // Open card is the same as a click.
  await card("Menu card").click({ button: "right" });
  await item("Open card").click();
  await expect(window).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(window).toBeHidden();

  // Delete card asks first.
  await card("Menu card").click({ button: "right" });
  await item("Delete card…").click();
  await page.getByRole("dialog", { name: "Delete card" }).getByRole("button", { name: "Delete card" }).click();
  await expect(card("Menu card")).toHaveCount(0);
});

test("Ctrl-click selects cards for one change to all of them", async ({ page }) => {
  await page.setViewportSize(WIDE);
  await page.goto(url());
  await expect(page.locator(".status")).toHaveText("connected");
  await enableBoard(page);

  await page.keyboard.press("F10");
  const view = page.getByRole("region", { name: "Board", exact: true });
  const list = (name: string) => view.getByRole("region", { name, exact: true });
  const card = (title: string) => view.getByRole("button", { name: new RegExp(`^E2E-\\d+ ${title}$`) });
  const window = page.getByRole("dialog", { name: /^Card E2E-\d+$/ });
  const item = (name: string) => page.getByRole("menuitem", { name, exact: true });

  await list("Backlog").getByRole("button", { name: "Add a card" }).click();
  const entry = list("Backlog").getByRole("textbox", { name: "Enter a title for this card…" });
  for (const title of ["First pick", "Second pick", "Left alone"]) {
    await entry.fill(title);
    await entry.press("Enter");
    // The board saves one change at a time.
    await expect(card(title)).toBeVisible();
  }
  await entry.press("Escape");

  // Ctrl-click picks without opening; a second Ctrl-click drops the card again.
  await card("First pick").click({ modifiers: ["ControlOrMeta"] });
  await card("Second pick").click({ modifiers: ["ControlOrMeta"] });
  await card("Left alone").click({ modifiers: ["ControlOrMeta"] });
  await card("Left alone").click({ modifiers: ["ControlOrMeta"] });
  await expect(window).toBeHidden();
  await expect(card("First pick")).toHaveAttribute("aria-pressed", "true");
  await expect(card("Left alone")).toHaveAttribute("aria-pressed", "false");

  // The right-click menu on a selected card changes every selected card.
  await card("Second pick").click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: "2 cards selected" })).toBeVisible();
  await item("Move to list").click();
  await item("Done").click();
  await expect(list("Done").getByRole("button", { name: /First pick$/ })).toBeVisible();
  await expect(list("Done").getByRole("button", { name: /Second pick$/ })).toBeVisible();
  await expect(list("Backlog").getByRole("button", { name: /Left alone$/ })).toBeVisible();

  // Dragging one card of the selection carries the others along, in board order.
  await drag(page, card("Second pick"), list("Backlog").getByRole("button", { name: /Left alone$/ }), "top");
  await expect(list("Backlog").getByRole("button", { name: /pick$|alone$/ })).toHaveText([
    /First pick/,
    /Second pick/,
    /Left alone/,
  ]);

  // Escape drops the selection; a plain click opens the card as before.
  await card("First pick").focus();
  await page.keyboard.press("Escape");
  await expect(card("First pick")).toHaveAttribute("aria-pressed", "false");
  await card("First pick").click({ modifiers: ["ControlOrMeta"] });
  await card("Second pick").click({ modifiers: ["ControlOrMeta"] });
  await card("Second pick").click({ button: "right" });
  await item("Delete 2 cards…").click();
  await page.getByRole("dialog", { name: "Delete cards" }).getByRole("button", { name: "Delete cards" }).click();
  await expect(card("First pick")).toHaveCount(0);
  await expect(card("Second pick")).toHaveCount(0);
  await card("Left alone").click();
  await expect(window).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(window).toBeHidden();

  // From the keyboard: Ctrl+Enter picks a focused card, Enter opens it.
  await card("Left alone").focus();
  await page.keyboard.press("Control+Enter");
  await expect(card("Left alone")).toHaveAttribute("aria-pressed", "true");
  await expect(window).toBeHidden();
  await page.keyboard.press("Control+Enter");
  await expect(card("Left alone")).toHaveAttribute("aria-pressed", "false");
  await page.keyboard.press("Enter");
  await expect(window).toBeVisible();
});

test("archived cards leave the lists, stay searchable and come back on Restore", async ({ page }) => {
  await page.setViewportSize(WIDE);
  await page.goto(url());
  await expect(page.locator(".status")).toHaveText("connected");
  await enableBoard(page);

  await page.keyboard.press("F10");
  const view = page.getByRole("region", { name: "Board", exact: true });
  const list = (name: string) => view.getByRole("region", { name, exact: true });
  const card = (title: string) => view.getByRole("button", { name: new RegExp(`^E2E-\\d+ ${title}$`) });
  const window = page.getByRole("dialog", { name: /^Card E2E-\d+$/ });
  const item = (name: string) => page.getByRole("menuitem", { name, exact: true });
  const archive = view.getByRole("region", { name: "Archived cards" });
  const archivedToggle = view.getByRole("button", { name: "Archived", exact: true });
  const banner = window.locator(".card-archived");
  const row = (title: string) => archive.getByRole("button", { name: new RegExp(`${title}`) });

  await list("TODO").getByRole("button", { name: "Add a card" }).click();
  const entry = list("TODO").getByRole("textbox", { name: "Enter a title for this card…" });
  for (const title of ["Shelved idea", "Finished chore", "Window card"]) {
    await entry.fill(title);
    await entry.press("Enter");
    await expect(card(title)).toBeVisible();
  }
  await entry.press("Escape");

  // From the card's menu: the card leaves its list.
  await card("Shelved idea").click({ button: "right" });
  await item("Archive").click();
  await expect(card("Shelved idea")).toHaveCount(0);

  // From the card window: the window closes with it.
  await card("Window card").click();
  await window.getByRole("button", { name: "Archive", exact: true }).click();
  await expect(window).toBeHidden();
  await expect(card("Window card")).toHaveCount(0);

  // A whole list at once, after a confirmation.
  await view.getByRole("button", { name: "List actions for TODO" }).click();
  await item("Archive all cards…").click();
  await page.getByRole("dialog", { name: "Archive list" }).getByRole("button", { name: "Archive cards" }).click();
  await expect(card("Finished chore")).toHaveCount(0);

  // Archived lists them, newest first, and the toolbar search narrows them.
  await archivedToggle.click();
  await expect(row("Finished chore")).toBeVisible();
  await expect(row("Shelved idea")).toContainText("from TODO");
  await view.getByRole("searchbox", { name: "Search cards" }).fill("shelved");
  await expect(row("Finished chore")).toHaveCount(0);
  await expect(row("Shelved idea")).toBeVisible();

  // An archived card opens read-only and restores from its window.
  await row("Shelved idea").click();
  await expect(banner).toContainText("Archived");
  await expect(window.getByRole("textbox", { name: "Card title" })).toHaveCount(0);
  await window.getByRole("button", { name: "Restore" }).click();
  await expect(banner).toHaveCount(0);
  await expect(window.getByRole("textbox", { name: "Card title" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(row("Shelved idea")).toHaveCount(0);

  // Restore on a row puts the card back at the end of the list it left.
  await view.getByRole("searchbox", { name: "Search cards" }).fill("");
  await archive
    .getByRole("listitem")
    .filter({ hasText: "Finished chore" })
    .getByRole("button", { name: "Restore" })
    .click();
  await expect(row("Finished chore")).toHaveCount(0);
  await archivedToggle.click();
  await expect(list("TODO").getByRole("button", { name: /Finished chore$/ })).toBeVisible();
  await expect(list("TODO").getByRole("button", { name: /Shelved idea$/ })).toBeVisible();
  await expect(card("Window card")).toHaveCount(0);
});

test("Ctrl+click on a card key in a terminal opens the card, an archived one in the archive", async ({ page }) => {
  await page.setViewportSize(WIDE);
  await page.goto(url());
  await expect(page.locator(".status")).toHaveText("connected");
  await enableBoard(page);

  await page.keyboard.press("F10");
  const view = page.getByRole("region", { name: "Board", exact: true });
  const list = view.getByRole("region", { name: "TODO", exact: true });
  const window = page.getByRole("dialog", { name: /^Card E2E-\d+$/ });
  await list.getByRole("button", { name: "Add a card" }).click();
  const entry = list.getByRole("textbox", { name: "Enter a title for this card…" });
  await entry.fill("Printed card");
  await entry.press("Enter");
  const card = view.getByRole("button", { name: /^E2E-\d+ Printed card$/ });
  await expect(card).toBeVisible();
  await entry.press("Escape");
  const key = /E2E-\d+/.exec((await card.getAttribute("aria-label")) ?? (await card.innerText()))![0];

  await page.getByRole("button", { name: "Add", exact: true }).click();
  await page.getByRole("menuitem", { name: /^Host shell/ }).click();
  await page.getByRole("menuitem", { name: /^E2E-Checkout/ }).click();
  const input = page.getByRole("textbox", { name: /^Terminal input for / });
  await expect(input).toBeFocused();
  const session = (await input.getAttribute("aria-label"))!.replace("Terminal input for ", "");
  try {
    // Cleared first, so the key starts the top row.
    await input.pressSequentially(`clear; echo ${key} done`);
    await input.press("Enter");
    const canvas = page.locator(".pane-host:not(.hidden) canvas.terminal-canvas");
    const position = { x: 4, y: 8 };
    const underline = page.locator(".terminal-link-hover");
    await expect(async () => {
      await canvas.hover({ position: { x: 4, y: 200 } });
      await canvas.hover({ position });
      await expect(underline).toHaveAttribute("title", new RegExp(`^${key} Printed card`), { timeout: 500 });
    }).toPass();
    await canvas.click({ position, modifiers: ["Control"] });
    await expect(window).toHaveAccessibleName(`Card ${key}`);
    await expect(window.locator(".card-archived")).toHaveCount(0);
    await window.getByRole("button", { name: "Archive", exact: true }).click();
    await expect(window).toBeHidden();

    await page.getByRole("treeitem", { name: new RegExp(`^${session}`) }).click();
    await expect(input).toBeFocused();
    await canvas.click({ position, modifiers: ["Control"] });
    await expect(window).toHaveAccessibleName(`Card ${key}`);
    await expect(window.locator(".card-archived")).toContainText("Archived");
    await page.keyboard.press("Escape");
    // The archive stays open until its own toggle closes it.
    const toggle = view.getByRole("button", { name: "Archived", exact: true });
    await expect(toggle).toHaveAttribute("aria-pressed", "true");
    await toggle.click();
    await expect(toggle).toHaveAttribute("aria-pressed", "false");
  } finally {
    await cleaned(await page.request.delete(`${url()}/api/sessions/${session}`));
  }
});

test("card descriptions and comments render Markdown", async ({ page }) => {
  await page.setViewportSize(WIDE);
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
  await entry.fill("Markdown card");
  await entry.press("Enter");
  await expect(card("Markdown card")).toBeVisible();
  await entry.press("Escape");
  await card("Markdown card").click();
  const window = page.getByRole("dialog", { name: /^Card E2E-\d+$/ });
  await window.getByRole("button", { name: "Add a more detailed description…" }).click();
  const description = "## Steps to reproduce\n\n- [x] Open the board";
  const draft = window.getByRole("textbox", { name: "Description" });
  await draft.fill(description);
  await draft.press("Control+Enter");
  await expect(window.getByRole("heading", { name: "Steps to reproduce" })).toBeVisible();
  const task = window.getByRole("region", { name: "Description" }).getByRole("checkbox");
  await expect(task).toBeChecked();
  await expect(task).toBeDisabled();
  await window.getByRole("button", { name: "Edit the description" }).click();
  await expect(window.getByRole("textbox", { name: "Description" })).toHaveValue(description);
  await window.getByRole("button", { name: "Cancel", exact: true }).click();

  const comment = window.getByRole("textbox", { name: "Comment" });
  await comment.fill("**Looks good**");
  await comment.press("Enter");
  await comment.press("Enter");
  await comment.pressSequentially("- Next step");
  await expect(comment).toHaveValue("**Looks good**\n\n- Next step");
  await comment.press("Control+Enter");
  await expect(comment).toHaveValue("");
  await expect(window.locator("li").filter({ hasText: /^Next step$/ })).toBeVisible();
  await expect(window.locator("strong").filter({ hasText: "Looks good" })).toBeVisible();
});

test("the board adds, drags, searches and edits cards", async ({ page }) => {
  await page.setViewportSize(WIDE);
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
  await list("TODO").getByRole("heading", { name: "TODO" }).click();
  const rename = list("TODO").getByRole("textbox", { name: "List name" });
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
  await title.fill("Discarded title");
  await title.press("Escape");
  await expect(title).toHaveValue("Renamed card");
  await page.waitForTimeout(300);
  await expect(card("Discarded title")).toHaveCount(0);
  await expect(card("Renamed card")).toBeVisible();

  await window.getByRole("button", { name: "Add a more detailed description…" }).click();
  await window.getByRole("textbox", { name: "Description" }).fill("Steps to reproduce");
  await window.getByRole("button", { name: "Save", exact: true }).click();
  await expect(window.getByText("Steps to reproduce")).toBeVisible();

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

/** A 1×1 transparent PNG. */
const PIXEL = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";

/** Paste a picture, optionally with text as office apps copy it, onto `target`. */
async function pastePicture(target: Locator, name: string, text?: string): Promise<void> {
  await target.evaluate(
    (element, [png, name, text]) => {
      const data = new DataTransfer();
      if (text) data.setData("text/plain", text);
      const bytes = Uint8Array.from(atob(png), (char) => char.charCodeAt(0));
      data.items.add(new File([bytes], name, { type: "image/png" }));
      element.dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
    },
    [PIXEL, name, text ?? ""] as const,
  );
}

test("the card window edits priority, labels, checklist and pictures", async ({ page }) => {
  await page.setViewportSize(WIDE);
  await page.goto(url());
  await expect(page.locator(".status")).toHaveText("connected");
  await enableBoard(page);

  await page.keyboard.press("F10");
  const view = page.getByRole("region", { name: "Board", exact: true });
  const list = view.getByRole("region", { name: "Backlog", exact: true });
  const tile = (title: string) => view.getByRole("button", { name: new RegExp(`^E2E-\\d+ ${title}$`) });
  await list.getByRole("button", { name: "Add a card" }).click();
  const entry = list.getByRole("textbox", { name: "Enter a title for this card…" });
  for (const title of ["Labelled card", "Metadata card"]) {
    await entry.fill(title);
    await entry.press("Enter");
    await expect(tile(title)).toBeVisible();
  }
  await entry.press("Escape");

  // A label on one card is offered on the next, once per case-insensitive name.
  await tile("Labelled card").click();
  const window = page.getByRole("dialog", { name: /^Card E2E-\d+$/ });
  const labels = window.getByRole("region", { name: "Labels" });
  await labels.getByRole("button", { name: "Add label" }).click();
  await labels.getByRole("textbox", { name: "Label" }).fill("Frontend");
  await labels.getByRole("textbox", { name: "Label" }).press("Enter");
  await expect(labels.getByRole("button", { name: "Remove label Frontend" })).toBeVisible();
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");
  await expect(window).toBeHidden();

  await tile("Metadata card").click();
  await expect(window).toBeVisible();
  await labels.getByRole("button", { name: "Add label" }).click();
  await labels.getByRole("textbox", { name: "Label" }).fill("front");
  await labels.getByRole("listbox", { name: "Labels on this board" }).getByRole("option", { name: "Frontend" }).click();
  await expect(labels.getByRole("button", { name: "Remove label Frontend" })).toBeVisible();
  const field = labels.getByRole("textbox", { name: "Label" });
  await field.fill("bug");
  await field.press("Enter");
  await field.fill("BUG");
  await field.press("Enter");
  await expect(labels.getByRole("button", { name: /^Remove label / })).toHaveCount(2);
  await labels.getByRole("button", { name: "Remove label Frontend" }).click();
  await expect(labels.getByRole("button", { name: /^Remove label / })).toHaveCount(1);
  await labels.getByRole("button", { name: "Done" }).click();

  await window.getByRole("button", { name: "Priority" }).click();
  await page.getByRole("menuitemcheckbox", { name: "Urgent", exact: true }).click();
  await expect(window.getByRole("button", { name: "Priority" })).toContainText("Urgent");

  // The checklist field stays open for the next item; items check, rename and go.
  const checklist = window.getByRole("region", { name: "Checklist" });
  await checklist.getByRole("button", { name: "Add an item" }).click();
  const item = checklist.getByRole("textbox", { name: "Checklist item" });
  for (const text of ["Schema", "Wire", "Docs"]) {
    await item.fill(text);
    await item.press("Enter");
    await expect(checklist.getByRole("checkbox", { name: `Check ${text}` })).toBeVisible();
  }
  await checklist.getByRole("button", { name: "Cancel" }).click();
  // The box shows the saved state until the daemon answers.
  await checklist.getByRole("checkbox", { name: "Check Schema" }).click();
  await expect(checklist.getByRole("checkbox", { name: "Uncheck Schema" })).toBeChecked();
  await checklist.getByRole("button", { name: "Remove Docs" }).click();
  await expect(checklist.getByRole("progressbar", { name: "Checklist progress" })).toHaveAttribute(
    "aria-valuemax",
    "2",
  );
  await expect(checklist.getByRole("progressbar", { name: "Checklist progress" })).toHaveAttribute(
    "aria-valuenow",
    "1",
  );
  await expect(checklist).toContainText("50%");

  // A picture pasted into a text field with its text stays a text paste; anywhere else it attaches.
  const pictures = window.getByRole("region", { name: "Pictures" });
  await pastePicture(window.getByRole("textbox", { name: "Comment" }), "office.png", "Quarterly numbers");
  await pastePicture(window, "screen.png");
  const thumbnail = pictures.getByRole("button", { name: "Open screen.png" });
  await expect(thumbnail).toBeEnabled();
  await expect(pictures.getByRole("button", { name: /^Open / })).toHaveCount(1);
  await thumbnail.click();
  const viewer = page.getByRole("dialog", { name: "screen.png" });
  await expect(viewer.getByRole("img", { name: "screen.png" })).toBeVisible();
  // Escape closes the picture, not the card.
  await page.keyboard.press("Escape");
  await expect(viewer).toBeHidden();
  await expect(window).toBeVisible();

  await page.keyboard.press("Escape");
  await expect(window).toBeHidden();
  const card = tile("Metadata card");
  await expect(card.locator(".board-label")).toHaveText(["bug"]);
  await expect(card.getByTitle("Urgent priority")).toBeVisible();
  await expect(card.getByTitle("1 of 2 checklist items done")).toBeVisible();
  await view.getByRole("searchbox", { name: "Search cards" }).fill("BUG");
  await expect(card).toBeVisible();
  await expect(tile("Labelled card")).toBeHidden();
  await view.getByRole("searchbox", { name: "Search cards" }).fill("");

  // Removing the picture leaves the card without one.
  await card.click();
  await pictures.getByRole("button", { name: "Remove screen.png" }).click();
  await expect(pictures.getByRole("button", { name: /^Open / })).toHaveCount(0);
});

test.describe("on a touchscreen", () => {
  test.use({ hasTouch: true });

  test("a held card follows the finger while the board stays put", async ({ page }) => {
    await page.setViewportSize({ width: 900, height: 800 });
    await page.goto(url());
    await expect(page.locator(".status")).toHaveText("connected");
    await enableBoard(page);
    await page.keyboard.press("F10");
    const view = page.getByRole("region", { name: "Board", exact: true });
    const first = view.locator("[data-column]").first();
    const title = `Touch ${Date.now().toString(36)}`;
    await first.getByRole("button", { name: "Add a card" }).click();
    const entry = first.getByRole("textbox", { name: "Enter a title for this card…" });
    await entry.fill(title);
    await entry.press("Enter");
    await entry.press("Escape");
    const card = view.getByRole("button", { name: new RegExp(`^E2E-\\d+ ${title}$`) });
    await expect(card).toBeVisible();

    const lists = view.locator(".board-lists");
    expect(await lists.evaluate((element) => element.scrollWidth > element.clientWidth)).toBe(true);
    await lists.evaluate((element) => {
      element.scrollLeft = 0;
    });
    const box = (await card.boundingBox())!;
    const cdp = await page.context().newCDPSession(page);
    let point = { x: Math.round(box.x + box.width / 2), y: Math.round(box.y + box.height / 2) };
    await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [point] });
    await page.waitForTimeout(450);
    await expect(view.locator(".board-ghost")).toBeVisible();
    // Leftward swipes would pan the board right if it moved with the finger.
    for (let step = 0; step < 8; step++) {
      point = { x: point.x - 8, y: point.y + 10 };
      await cdp.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: [point] });
    }
    expect(await lists.evaluate((element) => element.scrollLeft)).toBe(0);
    await expect(view.locator(".board-ghost")).toBeVisible();
    await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
    await expect(view.locator(".board-ghost")).toBeHidden();
    await expect(first.getByRole("button", { name: new RegExp(`${title}$`) })).toBeVisible();
  });
});
