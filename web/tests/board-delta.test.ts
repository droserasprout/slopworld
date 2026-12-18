import { create, type MessageInitShape } from "@bufbuild/protobuf";
import { describe, expect, it, vi } from "vitest";
import { applyDelta } from "../src/app/services/boardDelta";
import { BoardsService } from "../src/app/services/boards";
import {
  type BoardCard,
  BoardCardSchema,
  type BoardCatalog,
  BoardCatalogSchema,
  BoardColumnSchema,
  ProjectBoardSchema,
} from "../src/protocol/gen/slopworld_pb";
import { fakeHub } from "./fake-hub";

const card = (id: string, fields: MessageInitShape<typeof BoardCardSchema> = {}): BoardCard =>
  create(BoardCardSchema, { id, key: id.toUpperCase(), title: `Title ${id}`, ...fields });

/** One board `b`; each column lists its cards, or with `ids` places them as a delta. */
function catalog(
  revision: string,
  columns: Record<string, { cards: BoardCard[]; ids?: string[]; archived?: BoardCard[]; archivedIds?: string[] }>,
  delta = false,
): BoardCatalog {
  return create(BoardCatalogSchema, {
    revision,
    delta,
    summary: true,
    boards: [
      create(ProjectBoardSchema, {
        id: "b",
        name: "Board",
        columns: Object.entries(columns).map(([id, column]) =>
          create(BoardColumnSchema, {
            id,
            name: id,
            cards: column.cards,
            cardIds: column.ids ?? [],
            archivedCards: column.archived ?? [],
            archivedCardIds: column.archivedIds ?? [],
          }),
        ),
      }),
    ],
  });
}

const titles = (catalog: BoardCatalog | undefined, column: number) =>
  catalog?.boards[0]?.columns[column]?.cards.map((each) => each.title);

describe("applyDelta", () => {
  const held = catalog("s-1", { todo: { cards: [card("a"), card("b")] }, done: { cards: [card("c")] } });

  it("keeps held cards, takes changed ones, and follows the reply's places", () => {
    const reply = catalog(
      "s-2",
      {
        todo: { cards: [card("b", { title: "Renamed" })], ids: ["b", "new"] },
        done: { cards: [card("new", { title: "New" })], ids: ["c", "a"] },
      },
      true,
    );
    // A card the reply carries in another column than it places it is found by ID.
    reply.boards[0]!.columns[0]!.cards.push(...reply.boards[0]!.columns[1]!.cards.splice(0));
    const merged = applyDelta(held, reply);
    expect(merged?.revision).toBe("s-2");
    expect(merged?.delta).toBe(false);
    expect(titles(merged, 0)).toEqual(["Renamed", "New"]);
    expect(titles(merged, 1)).toEqual(["Title c", "Title a"]);
    expect(merged?.boards[0]?.columns[0]?.cardIds).toEqual([]);
    // The held catalog is not changed.
    expect(titles(held, 0)).toEqual(["Title a", "Title b"]);
  });

  it("drops cards the reply no longer places, archived ones included", () => {
    const withArchive = catalog("s-1", { todo: { cards: [card("a")], archived: [card("old")] } });
    const reply = catalog("s-2", { todo: { cards: [], ids: [], archivedIds: ["old"] } }, true);
    const merged = applyDelta(withArchive, reply);
    expect(titles(merged, 0)).toEqual([]);
    expect(merged?.boards[0]?.columns[0]?.archivedCards.map((each) => each.id)).toEqual(["old"]);
  });

  it("gives up on a place it cannot fill", () => {
    const reply = catalog("s-2", { todo: { cards: [], ids: ["a", "unknown"] } }, true);
    expect(applyDelta(held, reply)).toBeUndefined();
  });
});

describe("Board catalog reads", () => {
  it("reads summaries, then deltas since the held revision, and reads in full when a delta cannot be placed", async () => {
    const replies: BoardCatalog[] = [
      catalog("s-1", { todo: { cards: [card("a")] } }),
      catalog("s-2", { todo: { cards: [card("a", { title: "Changed" })], ids: ["a"] } }, true),
      catalog("s-3", { todo: { cards: [], ids: ["a", "ghost"] } }, true),
      catalog("s-3", { todo: { cards: [card("a"), card("ghost")] } }),
    ];
    const { hub, calls } = fakeHub({ "GET boards": () => replies.shift() });
    const service = new BoardsService(hub);
    const release = service.catalog.retain();
    await service.catalog.refresh();
    expect(titles(service.catalog.value.get() ?? undefined, 0)).toEqual(["Changed"]);
    await service.catalog.refresh();
    expect(titles(service.catalog.value.get() ?? undefined, 0)).toEqual(["Title a", "Title ghost"]);
    const queries = calls.map(({ options }) => (options as { query: object }).query);
    expect(queries[0]).toMatchObject({ summary: true, since: undefined, delta: undefined });
    expect(queries[1]).toMatchObject({ summary: true, since: "s-1", delta: true });
    expect(queries[2]).toMatchObject({ since: "s-2", delta: true });
    expect(queries[3]).toMatchObject({ summary: true, since: undefined, delta: undefined });
    release();
  });

  it("follows no push: project changes arrive through the polled board revision", async () => {
    const { hub, state } = fakeHub({ "GET boards": () => catalog("s-1", { todo: { cards: [card("a")] } }) });
    const on = vi.fn(() => () => {});
    state.on = on;
    const service = new BoardsService(hub);
    const releases = [service.watch(), service.watchTask("t").release, service.watchCard("a").release];
    await new Promise((done) => setTimeout(done, 0));
    expect(on).not.toHaveBeenCalled();
    for (const release of releases) release();
  });

  it("polls the catalog for a sole watcher, such as the session form's board choices", async () => {
    vi.useFakeTimers();
    try {
      const replies = [catalog("s-1", { todo: { cards: [card("a")] } }), catalog("s-2", { todo: { cards: [] } })];
      const { hub } = fakeHub({ "GET boards": () => replies.shift() });
      const service = new BoardsService(hub);
      const release = service.watch();
      await vi.advanceTimersByTimeAsync(0);
      expect(service.catalog.value.get()?.revision).toBe("s-1");
      await vi.advanceTimersByTimeAsync(2000);
      expect(service.catalog.value.get()?.revision).toBe("s-2");
      release();
    } finally {
      vi.useRealTimers();
    }
  });

  it("reads an opened card by itself, in full and with archived cards", async () => {
    const full = catalog("s-1", { todo: { cards: [card("a", { comments: [{ text: "Hi" }] })] } });
    const { hub, last } = fakeHub({ "GET boards": () => full });
    const service = new BoardsService(hub);
    const held = service.watchCard("a");
    await new Promise((done) => setTimeout(done, 0));
    expect(last("GET boards")).toMatchObject({ query: { card: "a", archived: true, summary: undefined } });
    expect(held.value.get()?.boards[0]?.columns[0]?.cards[0]?.comments[0]?.text).toBe("Hi");
    held.release();
  });
});
