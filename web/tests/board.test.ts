import { create, type MessageInitShape } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import {
  type BoardCard,
  BoardCardSchema,
  BoardColumnSchema,
  BoardLinkSchema,
  type ProjectBoard,
  ProjectBoardSchema,
  SessionViewSchema,
  TaskSchema,
} from "../src/protocol/gen/slopworld_pb";
import {
  archivedCards,
  assigneeChoices,
  assigneeLabel,
  boardColumns,
  boardLabel,
  cardMatches,
  checklistProgress,
  findCard,
  initials,
  type LinkContext,
  labelHue,
  labelSuggestions,
  linkKinds,
  linkLabel,
  linkReady,
  linkSuggestions,
  moveChangesNothing,
  oneLine,
  priorityLabel,
  resolveCard,
  shownBoard,
  storedTarget,
  suggestionText,
} from "../src/views/board/boardModel";

const session = (fields: MessageInitShape<typeof SessionViewSchema>) => create(SessionViewSchema, fields);
const card = (id: string, fields: MessageInitShape<typeof BoardCardSchema> = {}): BoardCard =>
  create(BoardCardSchema, { id, key: id.toUpperCase(), title: `Title ${id}`, ...fields });

function board(
  id: string,
  columns: Record<string, BoardCard[]>,
  fields: MessageInitShape<typeof ProjectBoardSchema> = {},
): ProjectBoard {
  return create(ProjectBoardSchema, {
    id,
    name: id,
    prefix: "B",
    columns: Object.entries(columns).map(([name, cards]) => create(BoardColumnSchema, { id: name, name, cards })),
    ...fields,
  });
}

const ids = (cards: readonly BoardCard[]) => cards.map((each) => each.id);

describe("no-op drops", () => {
  const sample = board("b", { todo: [card("a"), card("b")], done: [card("c")] });
  const shown = boardColumns(sample, "", null, null);

  it("skips a card or column dropped back before its own neighbour", () => {
    expect(moveChangesNothing(shown, { kind: "card", cards: ["a"], column: "todo", before: "b" })).toBe(true);
    expect(moveChangesNothing(shown, { kind: "card", cards: ["b"], column: "todo", before: "" })).toBe(true);
    expect(moveChangesNothing(shown, { kind: "column", column: "todo", before: "done" })).toBe(true);
    expect(moveChangesNothing(shown, { kind: "column", column: "done", before: "" })).toBe(true);
  });

  it("saves a real move, and any group move", () => {
    expect(moveChangesNothing(shown, { kind: "card", cards: ["a"], column: "todo", before: "" })).toBe(false);
    expect(moveChangesNothing(shown, { kind: "card", cards: ["c"], column: "todo", before: "" })).toBe(false);
    expect(moveChangesNothing(shown, { kind: "column", column: "done", before: "todo" })).toBe(false);
    expect(moveChangesNothing(shown, { kind: "card", cards: ["a", "b"], column: "todo", before: "" })).toBe(false);
  });
});

describe("board filters", () => {
  const sample = board("b", {
    todo: [
      card("a", { title: "Fix login", assignee: "host" }),
      card("b", { description: "flaky TEST", assignee: "bot" }),
    ],
    done: [card("c", { previousKeys: ["OLD-7"] })],
  });

  it("matches key, former keys, title and description, case-insensitively", () => {
    expect(ids(boardColumns(sample, "login", null, null)[0]!.cards)).toEqual(["a"]);
    expect(ids(boardColumns(sample, "test", null, null)[0]!.cards)).toEqual(["b"]);
    expect(ids(boardColumns(sample, "old-7", null, null)[1]!.cards)).toEqual(["c"]);
    expect(ids(boardColumns(sample, " b ", null, null)[0]!.cards)).toEqual(["b"]);
  });

  it("filters by assignee, with empty as unassigned and null as anyone", () => {
    expect(ids(boardColumns(sample, "", "bot", null)[0]!.cards)).toEqual(["b"]);
    expect(ids(boardColumns(sample, "", "", null)[1]!.cards)).toEqual(["c"]);
    expect(boardColumns(sample, "", null, null).map((column) => column.cards.length)).toEqual([2, 1]);
  });

  it("keeps the unfiltered count for each list", () => {
    expect(boardColumns(sample, "login", null, null).map((column) => column.total)).toEqual([2, 1]);
  });
});

describe("pending moves", () => {
  const sample = board("b", { todo: [card("a"), card("b"), card("c")], done: [card("d")] });

  it("shows a card move before the daemon answers", () => {
    const columns = boardColumns(sample, "", null, { kind: "card", cards: ["a"], column: "done", before: "d" });
    expect(columns.map((column) => ids(column.cards))).toEqual([
      ["b", "c"],
      ["a", "d"],
    ]);
  });

  it("appends a card when before is empty, and reorders within a list", () => {
    expect(
      ids(boardColumns(sample, "", null, { kind: "card", cards: ["a"], column: "todo", before: "" })[0]!.cards),
    ).toEqual(["b", "c", "a"]);
    expect(
      ids(boardColumns(sample, "", null, { kind: "card", cards: ["c"], column: "todo", before: "a" })[0]!.cards),
    ).toEqual(["c", "a", "b"]);
  });

  it("lands a selection together, in the given order, before the same card", () => {
    const columns = boardColumns(sample, "", null, { kind: "card", cards: ["a", "c"], column: "done", before: "d" });
    expect(columns.map((column) => ids(column.cards))).toEqual([["b"], ["a", "c", "d"]]);
  });

  it("moves a list before another or to the end", () => {
    expect(
      boardColumns(sample, "", null, { kind: "column", column: "done", before: "todo" }).map((column) => column.id),
    ).toEqual(["done", "todo"]);
    expect(
      boardColumns(sample, "", null, { kind: "column", column: "todo", before: "" }).map((column) => column.id),
    ).toEqual(["done", "todo"]);
  });

  it("ignores a move whose card has gone", () => {
    const columns = boardColumns(sample, "", null, { kind: "card", cards: ["zz"], column: "done", before: "" });
    expect(columns.map((column) => ids(column.cards))).toEqual([["a", "b", "c"], ["d"]]);
  });
});

describe("assignees and labels", () => {
  it("labels the host as You and an empty assignee as Unassigned", () => {
    expect(assigneeLabel("")).toBe("Unassigned");
    expect(assigneeLabel("host")).toBe("You");
    expect(assigneeLabel("alice")).toBe("alice");
  });

  it("lists Unassigned, You, agents before workers, then names only on cards", () => {
    const sample = board("b", { todo: [card("a", { assignee: "zed" }), card("b", { assignee: "alice" })] });
    const choices = assigneeChoices(sample, [
      session({ name: "w1", worker: { enabled: true } }),
      session({ name: "bob", worker: { enabled: false } }),
      session({ name: "alice" }),
    ]);
    expect(choices.map((choice) => choice.label)).toEqual([
      "Unassigned",
      "You",
      "Agent · alice",
      "Agent · bob",
      "Worker · w1",
      "zed",
    ]);
  });

  it("offers only agents and workers, classified as the sidebar does", () => {
    // The wire always carries a worker view object; its presence alone is not a worker.
    const choices = assigneeChoices(board("b", {}), [
      session({ name: "infra-ol", worker: { enabled: false } }),
      session({ name: "w2", ephemeral: true, worker: { enabled: true } }),
      session({ name: "depot-zsh", host: true }),
      session({ name: "2c397e31cff0911d", host: true, ephemeral: true, launch: { cmd: "make" } }),
      session({ name: "Spotify-device", ephemeral: true }),
    ]);
    expect(choices.map((choice) => choice.label)).toEqual(["Unassigned", "You", "Agent · infra-ol", "Worker · w2"]);
  });

  it("adds the board ID only when another board shares the name", () => {
    const one = board("p1", {}, { name: "Main" });
    const two = board("p2", {}, { name: "Main", archived: true });
    const other = board("p3", {}, { name: "Other" });
    expect(boardLabel([one, two, other], one)).toBe("Main · p1");
    expect(boardLabel([one, two, other], two)).toBe("Main (archived) · p2");
    expect(boardLabel([one, two, other], other)).toBe("Other");
  });

  it("draws initials, and You for the host", () => {
    expect(initials("host")).toBe("You");
    expect(initials("code-reviewer")).toBe("CR");
    expect(initials("alice")).toBe("AL");
  });
});

describe("card links", () => {
  const here = board("here", { todo: [card("a", { key: "K-1" }), card("b", { key: "K-2" })] });
  const there = board("there", { todo: [card("c", { key: "K-1" }), card("d", { key: "X-9", title: "Elsewhere" })] });
  const task = create(TaskSchema, { id: "t1", body: "Do the thing", status: "working" });
  const context: LinkContext = {
    boards: [here, there],
    board: here,
    tasks: [task],
    worktrees: [{ id: "wt-1", project: "proj", label: "feature" }],
  };

  it("resolves IDs exactly, unique keys anywhere, and shared keys on the owner's board", () => {
    expect(resolveCard([here, there], here, "d")?.card.id).toBe("d");
    expect(resolveCard([here, there], here, "x-9")?.card.id).toBe("d");
    expect(resolveCard([here, there], here, "K-1")?.card.id).toBe("a");
    expect(resolveCard([here, there], there, "K-1")?.card.id).toBe("c");
    expect(resolveCard([here, there], here, "nope")).toBeUndefined();
  });

  it("resolves archived cards and former keys, and labels archived destinations", () => {
    const gone = card("g", { key: "N-5", title: "Shipped", previousKeys: ["OLD-5"], archivedMs: 5n });
    const archive = board("archive", { todo: [] });
    archive.columns[0]!.archivedCards = [gone];
    const boards = [here, archive];
    expect(resolveCard(boards, here, "g")?.card.id).toBe("g");
    expect(resolveCard(boards, here, "old-5")?.card.id).toBe("g");
    const link = create(BoardLinkSchema, { kind: "card", target: "g" });
    expect(linkLabel(link, { ...context, boards })).toBe("N-5 · Shipped (archived)");
  });

  it("labels card, worktree and task links", () => {
    const link = (kind: string, target: string) => create(BoardLinkSchema, { kind, target });
    expect(linkLabel(link("card", "d"), context)).toBe("X-9 · Elsewhere");
    expect(linkLabel(link("worktree", "wt-1"), context)).toBe("feature");
    expect(linkLabel(link("worktree", "wt-gone"), context)).toBe("wt-gone");
    expect(linkLabel(link("task", "t1"), context)).toBe("Do the thing · working");
    expect(linkLabel(link("url", "https://x"), context)).toBe("https://x");
  });

  it("stores a card link and a picked worktree by ID", () => {
    expect(storedTarget("card", "x-9", context)).toBe("d");
    expect(storedTarget("worktree", "feature", context, context.worktrees[0])).toBe("wt-1");
    expect(storedTarget("worktree", "typed", context, context.worktrees[0])).toBe("typed");
  });

  it("refuses empty values, the card itself, unknown cards and links it already has", () => {
    const owner = card("a", { key: "K-1", links: [create(BoardLinkSchema, { kind: "card", target: "d" })] });
    expect(linkReady("url", "  ", owner, context)).toBe(false);
    expect(linkReady("card", "K-1", owner, context)).toBe(false);
    expect(linkReady("card", "nope", owner, context)).toBe(false);
    expect(linkReady("card", "X-9", owner, context)).toBe(false);
    expect(linkReady("card", "K-2", owner, context)).toBe(true);
  });

  it("suggests other cards, tasks and worktrees matching the text, at most six", () => {
    const owner = here.columns[0]!.cards[0]!;
    expect(linkSuggestions("card", "else", owner, context).map((choice) => choice.value)).toEqual(["d"]);
    expect(linkSuggestions("card", "", owner, context).map((choice) => choice.value)).not.toContain("a");
    expect(linkSuggestions("task", "thing", owner, context).map((choice) => choice.value)).toEqual(["t1"]);
    expect(linkSuggestions("worktree", "", owner, context)[0]).toEqual({
      value: "wt-1",
      label: "proj / feature",
    });
    const many = board("many", { todo: Array.from({ length: 9 }, (_, i) => card(`m${i}`)) });
    expect(
      linkSuggestions("card", "", many.columns[0]!.cards[0]!, { ...context, boards: [many], board: many }),
    ).toHaveLength(6);
  });

  it("fills a picked card by key when the key resolves back to it", () => {
    expect(suggestionText("card", { value: "d", label: "" }, context)).toBe("X-9");
    expect(suggestionText("card", { value: "c", label: "" }, context)).toBe("c");
    expect(suggestionText("worktree", { value: "wt-1", label: "" }, context)).toBe("feature");
  });

  it("offers the standard kinds, then kinds other cards use", () => {
    const custom = board("c", { todo: [card("a", { links: [create(BoardLinkSchema, { kind: "pr", target: "1" })] })] });
    expect(linkKinds(custom)).toEqual(["worktree", "task", "card", "branch", "file", "url", "pr"]);
  });
});

describe("labels, priority and checklist", () => {
  const labelled = board("b", {
    todo: [card("a", { labels: ["UI", "bug"] }), card("b", { labels: ["Ui", "docs"] })],
  });
  const first = labelled.columns[0]!.cards[0]!;

  it("suggests board labels missing from the card, once per case-insensitive name", () => {
    expect(labelSuggestions(labelled, first, "")).toEqual(["docs"]);
    expect(labelSuggestions(labelled, card("c"), "")).toEqual(["bug", "docs", "UI"]);
    expect(labelSuggestions(labelled, card("c"), "D")).toEqual(["docs"]);
  });

  it("gives a label the same hue regardless of case", () => {
    expect(labelHue("Bug")).toBe(labelHue("bug"));
    expect(labelHue("bug")).toBeGreaterThanOrEqual(0);
    expect(labelHue("bug")).toBeLessThan(360);
  });

  it("finds cards by label in search", () => {
    expect(cardMatches(first, "bu", null)).toBe(true);
    expect(cardMatches(first, "docs", null)).toBe(false);
  });

  it("names priorities and counts finished checklist items", () => {
    expect(priorityLabel("")).toBe("No priority");
    expect(priorityLabel("urgent")).toBe("Urgent");
    const checked = card("c", {
      checklist: [
        { id: 1n, text: "x", done: true },
        { id: 2n, text: "y" },
      ],
    });
    expect(checklistProgress(checked)).toEqual({ done: 1, total: 2 });
  });
});

describe("shown board", () => {
  const boards = [board("a", {}), board("b", {}), board("c", {})];
  const shown = (pane?: string, remembered?: string) => shownBoard(boards, pane, remembered)?.id;

  it("prefers the pane's board, then this device's last pick, then the first", () => {
    expect(shown("c", "b")).toBe("c");
    expect(shown(undefined, "b")).toBe("b");
    expect(shown("", "b")).toBe("b");
    expect(shown()).toBe("a");
  });

  it("falls through a board that has gone", () => {
    expect(shown("gone", "b")).toBe("b");
    expect(shown("gone", "gone too")).toBe("a");
    expect(shownBoard([], "a", "b")).toBeUndefined();
  });
});

describe("archived cards", () => {
  const archived = board("b", { todo: [card("live")] });
  archived.columns[0]!.archivedCards = [
    card("old", { archivedMs: 1000n, title: "Fix login" }),
    card("new", { archivedMs: 3000n, assignee: "bot" }),
  ];
  archived.columns.push(
    create(BoardColumnSchema, { id: "done", name: "Done", archivedCards: [card("mid", { archivedMs: 2000n })] }),
  );

  it("lists them newest first with the list each left, through the board filters", () => {
    expect(archivedCards(archived, "", null).map(({ column, card }) => `${column}:${card.id}`)).toEqual([
      "todo:new",
      "Done:mid",
      "todo:old",
    ]);
    expect(ids(archivedCards(archived, "login", null).map(({ card }) => card))).toEqual(["old"]);
    expect(ids(archivedCards(archived, "", "bot").map(({ card }) => card))).toEqual(["new"]);
  });

  it("stays off the lists, but an open card still finds them", () => {
    expect(boardColumns(archived, "", null, null).flatMap((column) => ids(column.cards))).toEqual(["live"]);
    expect(findCard([archived], "mid")?.card.archivedMs).toBe(2000n);
    expect(findCard([archived], "live")?.board.id).toBe("b");
    expect(findCard([archived], "gone")).toBeUndefined();
  });
});

describe("oneLine", () => {
  it("joins what the daemon refuses in a title", () => {
    expect(oneLine(" Fix the\r\n  board\tnow \n")).toBe("Fix the board now");
  });
});
