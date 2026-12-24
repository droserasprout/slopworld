import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { BoardCatalogSchema } from "../src/protocol/gen/slopworld_pb";
import { knownCard, mayNameCard } from "../src/views/terminal/cardLinks";

describe("card keys in a terminal", () => {
  const catalog = create(BoardCatalogSchema, {
    boards: [
      {
        id: "b1",
        prefix: "SW",
        columns: [{ id: "c1", cards: [{ id: "c-1", key: "SW-1", title: "First", previousKeys: ["OLD-1"] }] }],
      },
    ],
  });

  it("may name a card only with a prefix the boards use or used", () => {
    expect(["SW-1", "SW-999", "OLD-1", "UTF-8", "SHA-256"].filter((key) => mayNameCard(catalog, key))).toEqual([
      "SW-1",
      "SW-999",
      "OLD-1",
    ]);
  });

  it("are looked up when no catalog is read, but known only from one", () => {
    expect(mayNameCard(null, "UTF-8")).toBe(true);
    expect(knownCard(null, "SW-1")).toBeUndefined();
    expect(knownCard(catalog, "OLD-1")?.title).toBe("First");
    expect(knownCard(catalog, "SW-999")).toBeUndefined();
  });
});
