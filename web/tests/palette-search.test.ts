import { describe, expect, it } from "vitest";
import { fuzzyMatch, highlightRuns } from "../src/workspace/fuzzy";
import { loadHistory, searchCommands, searchOptions, trackHistory } from "../src/workspace/paletteSearch";

describe("fuzzy matching", () => {
  it("needs every term, in any order", () => {
    expect(fuzzyMatch("Agent: Open Terminal", "term agent")).not.toBeNull();
    expect(fuzzyMatch("Agent: Open Terminal", "term xyz")).toBeNull();
    expect(fuzzyMatch("", "a")).toBeNull();
    expect(fuzzyMatch("Anything", "  ")).toEqual({ score: 0, hits: [] });
  });

  it("prefers word starts and whole terms over mid-word hits", () => {
    const start = fuzzyMatch("Git: Stage All", "sa")!.score;
    const middle = fuzzyMatch("Git: Unstage All", "sa")!.score;
    expect(start).toBeGreaterThan(middle);
    expect(fuzzyMatch("View: Zoom In", "zoom")!.score).toBeGreaterThan(
      fuzzyMatch("View: Toggle Board", "zoom")?.score ?? -Infinity,
    );
  });

  it("keeps positions in text whose lower case is longer", () => {
    expect(fuzzyMatch("İİ notes.txt", "txt")!.hits).toEqual([9, 10, 11]);
    expect(fuzzyMatch("İstanbul.TXT", "txt")!.hits).toEqual([9, 10, 11]);
    expect(fuzzyMatch("İstanbul", "İst")!.hits).toEqual([0, 1, 2]);
  });

  it("marks the matched positions as runs", () => {
    const match = fuzzyMatch("Help: Keyboard Shortcuts", "key")!;
    expect(match.hits).toEqual([6, 7, 8]);
    expect(highlightRuns("Help: Key", match.hits)).toEqual([
      { text: "Help: ", hit: false },
      { text: "Key", hit: true },
    ]);
  });
});

describe("palette search", () => {
  const entries = [
    { label: "Agent: Start", id: "agent.start", group: "Agent", enabled: true },
    { label: "View: Back", id: "view.back", group: "View", enabled: false },
    { label: "Agent: Stop", id: "agent.stop", group: "Agent", enabled: true },
    { label: "View: Zoom In", id: "view.zoom-in", group: "View", enabled: true },
  ];

  it("lists enabled recent commands first, then groups in catalog order", () => {
    const result = searchCommands(entries, "", ["view.zoom-in", "view.back", "gone"]);
    expect(result.recentCount).toBe(1);
    expect(result.hits.map((hit) => hit.index)).toEqual([3, 0, 2]);
  });

  it("ranks by score, breaks ties by recency, and matches hidden IDs last", () => {
    const tie = searchCommands(entries, "agent st", ["agent.stop"]);
    expect(tie.hits.map((hit) => hit.index).slice(0, 2)).toEqual([2, 0]);
    const byId = searchCommands(entries, "zoom-in", []);
    expect(byId.hits.map((hit) => hit.index)).toEqual([3]);
    expect(byId.hits[0]!.hits).toEqual([]);
  });

  it("keeps placeholder rows until a filter and drops them after", () => {
    const options = [
      { label: "(no agents)", enabled: false },
      { label: "alpha", enabled: true },
    ];
    expect(searchOptions(options, "").map((hit) => hit.index)).toEqual([0, 1]);
    expect(searchOptions(options, "a").map((hit) => hit.index)).toEqual([1]);
  });

  it("keeps eight known, distinct history entries, newest first", () => {
    const known = new Set(["a", "b", "c", "d", "e", "f", "g", "h", "i"]);
    expect(loadHistory(["a", "x", "a", "b"], known)).toEqual(["a", "b"]);
    expect(loadHistory("a", known)).toEqual([]);
    expect(loadHistory([..."abcdefghi"], known)).toHaveLength(8);
    expect(trackHistory(["a", "b"], "a")).toBeNull();
    expect(trackHistory(["a", "b"], "b")).toEqual(["b", "a"]);
    expect(trackHistory([..."abcdefgh"], "i")).toEqual([..."iabcdefg"]);
  });
});
