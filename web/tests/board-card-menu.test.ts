import { create } from "@bufbuild/protobuf";
import { describe, expect, it, vi } from "vitest";
import { BoardCardSchema, BoardColumnSchema, ProjectBoardSchema } from "../src/protocol/gen/slopworld_pb";
import { columnRoleItems, roleLabel } from "../src/views/board/boardModel";
import { type CardMenuContext, cardMenuItems, selectionMenuItems } from "../src/views/board/cardMenu";

const card = create(BoardCardSchema, { id: "c1", key: "B-1", title: "Fix login", assignee: "bot", priority: "high" });
const board = create(ProjectBoardSchema, {
  id: "b",
  name: "b",
  prefix: "B",
  columns: [
    create(BoardColumnSchema, { id: "todo", name: "Todo", cards: [card] }),
    create(BoardColumnSchema, { id: "done", name: "Done", cards: [] }),
  ],
});

function menu(fields: Partial<CardMenuContext> = {}) {
  const context = {
    board,
    card,
    writable: true,
    admin: true,
    busy: false,
    assignees: [
      { value: "", label: "Unassigned" },
      { value: "bot", label: "Agent · bot" },
    ],
    project: "slopworld",
    projects: ["slopworld", "other"],
    open: vi.fn(),
    save: vi.fn(),
    spawn: vi.fn(),
    archive: vi.fn(),
    remove: vi.fn(),
    ...fields,
  } satisfies CardMenuContext;
  const items = cardMenuItems(context);
  const row = (label: string) => items.find((item) => item.label === label)!;
  const labels = items.filter((item) => !item.separator).map((item) => item.label);
  return { context, items, row, labels };
}

describe("card menu", () => {
  it("offers the card window's actions on a writable board", () => {
    expect(menu().labels).toEqual([
      "Open card",
      "Move to list",
      "Assign to",
      "Priority",
      "Spawn worker",
      "Archive",
      "Delete card…",
    ]);
  });

  it("archives the card", () => {
    const { row, context } = menu();
    row("Archive").run!();
    expect(context.archive).toHaveBeenCalledOnce();
  });

  it("only opens the card on a read-only or archived board", () => {
    const { labels, row, context } = menu({ writable: false });
    expect(labels).toEqual(["Open card"]);
    row("Open card").run!();
    expect(context.open).toHaveBeenCalledOnce();
  });

  it("keeps Delete card for board admins", () => {
    expect(menu({ admin: false }).labels).not.toContain("Delete card…");
    expect(menu().row("Delete card…").danger).toBe(true);
  });

  it("ticks the current list, assignee and priority, and saves only a different pick", () => {
    const { row, context } = menu();
    const lists = row("Move to list").children!();
    expect(lists.map((item) => [item.label, item.checked])).toEqual([
      ["Todo", true],
      ["Done", false],
    ]);
    lists[0]!.run!();
    expect(context.save).not.toHaveBeenCalled();
    lists[1]!.run!();
    expect(context.save).toHaveBeenLastCalledWith({ action: "move-card", column: "done" });

    const assignees = row("Assign to").children!();
    expect(assignees.find((item) => item.checked)?.label).toBe("Agent · bot");
    assignees[0]!.run!();
    expect(context.save).toHaveBeenLastCalledWith({ action: "assign", text: "" });

    const priorities = row("Priority").children!();
    expect(priorities.find((item) => item.checked)?.label).toBe("High");
    priorities.find((item) => item.label === "No priority")!.run!();
    expect(context.save).toHaveBeenLastCalledWith({ action: "priority", text: "" });
    expect(context.save).toHaveBeenCalledTimes(3);
  });

  it("spawns in the board's project, or asks which when the board has none", () => {
    const own = menu();
    expect(own.row("Spawn worker").children).toBeUndefined();
    own.row("Spawn worker").run!();
    expect(own.context.spawn).toHaveBeenCalledWith("slopworld");

    const loose = menu({ project: undefined });
    expect(loose.row("Spawn worker").run).toBeUndefined();
    const projects = loose.row("Spawn worker").children!();
    expect(projects.map((item) => item.label)).toEqual(["slopworld", "other"]);
    projects[1]!.run!();
    expect(loose.context.spawn).toHaveBeenCalledWith("other");
  });

  it("disables every change while another one is saving, but still opens the card", () => {
    const { items } = menu({ busy: true });
    const rows = items.filter((item) => !item.separator);
    expect(rows.filter((item) => !item.disabled).map((item) => item.label)).toEqual(["Open card"]);
  });
});

describe("selection menu", () => {
  const context = (admin: boolean) => ({
    board,
    cards: ["c1", "c2"],
    admin,
    busy: false,
    assignees: [{ value: "bot", label: "Agent · bot" }],
    saveAll: vi.fn(),
    archiveAll: vi.fn(),
    removeAll: vi.fn(),
    clear: vi.fn(),
  });

  it("applies a list, assignee or priority to every selected card", () => {
    const shown = context(true);
    const items = selectionMenuItems(shown);
    expect(items.filter((item) => !item.separator).map((item) => item.label)).toEqual([
      "2 cards selected",
      "Move to list",
      "Assign to",
      "Priority",
      "Archive 2 cards",
      "Clear selection",
      "Delete 2 cards…",
    ]);
    const row = (label: string) => items.find((item) => item.label === label)!;
    (row("Move to list").children as () => { label: string; run?: () => void }[])().find(
      (item) => item.label === "Done",
    )!.run!();
    expect(shown.saveAll).toHaveBeenCalledWith({ action: "move-card", column: "done" });
    (row("Assign to").children as () => { label: string; run?: () => void }[])()[0]!.run!();
    expect(shown.saveAll).toHaveBeenCalledWith({ action: "assign", text: "bot" });
    row("Archive 2 cards").run!();
    expect(shown.archiveAll).toHaveBeenCalledOnce();
  });

  it("offers deletion only to board admins", () => {
    expect(selectionMenuItems(context(false)).some((item) => item.label.startsWith("Delete"))).toBe(false);
  });
});

describe("column role menu", () => {
  const columns = [
    { id: "a", name: "Todo", role: "backlog" },
    { id: "b", name: "Shipped", role: "done" },
    { id: "c", name: "Ideas", role: "" },
  ];

  it("ticks the column's role and refuses roles another column holds", () => {
    const set = vi.fn();
    const items = columnRoleItems(columns[0]!, columns, set);
    const row = (label: string) => items.find((item) => item.label === label)!;
    expect(row("Backlog").checked).toBe(true);
    expect(row("Done").disabled).toBe(true);
    expect(row("Done").tip).toContain("Shipped");
    expect(row("Review").disabled).toBe(false);
    row("Review").run!();
    expect(set).toHaveBeenCalledWith("review");
    row("No role").run!();
    expect(set).toHaveBeenLastCalledWith("");
  });

  it("does nothing for the role the column already holds", () => {
    const set = vi.fn();
    const items = columnRoleItems(columns[2]!, columns, set);
    expect(items.find((item) => item.label === "No role")!.checked).toBe(true);
    items.find((item) => item.label === "No role")!.run!();
    items.find((item) => item.label === "Ready")!.run!();
    expect(set.mock.calls).toEqual([["ready"]]);
    expect(roleLabel("in_progress")).toBe("In progress");
  });
});
