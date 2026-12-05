import { describe, expect, it } from "vitest";
import { ScopeChoices, scopeKey } from "../src/app/services/scopeChoices";

describe("checkout choices", () => {
  it("chooses Main by default and other worktrees by exception", () => {
    const choices = new ScopeChoices();
    expect(choices.chosen("p", "main")).toBe(true);
    expect(choices.chosen("p", "")).toBe(true);
    expect(choices.chosen("p", "topic")).toBe(false);
    const toggled = choices.toggle("p", "topic", ["main", "topic"]).toggle("p", "main", ["main", "topic"]);
    expect(toggled.chosen("p", "topic")).toBe(true);
    expect(toggled.chosen("p", "main")).toBe(false);
    expect(toggled.save()).toEqual([scopeKey("p", "main"), scopeKey("p", "topic")].sort());
  });

  it("covers future worktrees under All and leaves All with the current ones chosen", () => {
    const all = new ScopeChoices().selectAll("p");
    expect(all.chosen("p", "later")).toBe(true);
    const leaving = all.toggle("p", "topic", ["main", "topic", "later"]);
    expect(leaving.allChosen("p")).toBe(false);
    expect(["main", "topic", "later"].map((tree) => leaving.chosen("p", tree))).toEqual([true, false, true]);
    expect(new ScopeChoices().deselectAll("p").chosen("p", "main")).toBe(false);
  });

  it("keeps other projects' choices when clearing one", () => {
    const choices = new ScopeChoices().select("a", "topic").select("b", "topic").selectAll("a");
    expect(choices.chosen("b", "topic")).toBe(true);
    expect(choices.save()).toEqual([scopeKey("a", ""), scopeKey("b", "topic")].sort());
  });
});
