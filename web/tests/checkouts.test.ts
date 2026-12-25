import { describe, expect, it } from "vitest";
import type { BrowseScope } from "../src/app/services/projects";
import { checkoutHeadings, checkoutLabel, FoldState } from "../src/sidebar/browse/checkouts";

const scope = (project: string, worktree: string, branch = ""): BrowseScope => ({
  key: `${project}/${worktree}`,
  project,
  projectId: project,
  worktree,
  branch,
  name: worktree === "main" ? "Main checkout" : worktree,
  label: project,
  root: `/src/${project}/${worktree}`,
});

describe("fold state", () => {
  it.each([false, true])("folds and unfolds keys from either start (folded: %s)", (startsFolded) => {
    const folds = new FoldState(startsFolded);
    expect(folds.isCollapsed("new")).toBe(startsFolded);
    folds.toggle("a");
    expect(folds.isCollapsed("a")).toBe(!startsFolded);
    folds.setAll(["a", "b"], true);
    expect([folds.isCollapsed("a"), folds.isCollapsed("b")]).toEqual([true, true]);
    folds.setAll(["a", "b"], false);
    expect([folds.isCollapsed("a"), folds.isCollapsed("b")]).toEqual([false, false]);
    expect(folds.isCollapsed("new")).toBe(startsFolded);
  });
});

describe("checkout headings", () => {
  it("merges a project whose only checkout is main into one row", () => {
    const headings = checkoutHeadings([scope("app", "main", "trunk")], (entry) => entry.branch);
    expect(headings.map(({ label, depth, scope }) => [label, depth, scope?.worktree])).toEqual([["app", 0, "main"]]);
  });

  it("nests worktrees under a project heading with their branches", () => {
    const headings = checkoutHeadings(
      [scope("app", "main", "trunk"), scope("app", "topic", "feature")],
      (entry) => entry.branch,
    );
    expect(headings.map(({ label, depth, parentKey }) => [label, depth, !!parentKey])).toEqual([
      ["app", 0, false],
      ["trunk", 1, true],
      ["topic  · feature", 1, true],
    ]);
  });

  it("shows the main branch in Git only", () => {
    const git = checkoutHeadings([scope("app", "main", "trunk")], (entry) => entry.branch, true);
    expect(git[0]!.label).toBe("app  · trunk");
    const nested = checkoutHeadings([scope("app", "main", "trunk"), scope("app", "x")], (entry) => entry.branch, true);
    expect(nested[1]!.label).toBe("· trunk");
  });

  it("labels a checkout without a branch by its name", () => {
    expect(checkoutLabel(scope("app", "topic"), "")).toBe("topic");
    expect(checkoutLabel(scope("app", "main"), "")).toBe("");
  });

  it("names a branch only when it differs from the worktree", () => {
    expect(checkoutLabel(scope("app", "topic"), "topic")).toBe("topic");
    expect(checkoutLabel(scope("app", "topic"), "other")).toBe("topic  · other");
  });
});
