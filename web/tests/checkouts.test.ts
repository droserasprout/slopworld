import { describe, expect, it } from "vitest";
import type { BrowseScope } from "../src/app/services/projects";
import { effectiveTools, resolveBat } from "../src/app/services/readers";
import { checkoutHeadings, checkoutLabel } from "../src/sidebar/browse/checkouts";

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
});

describe("reader tools", () => {
  it("resolves Auto to the daemon's host commands and keeps explicit choices", () => {
    const tools = effectiveTools(
      { pager: "auto", highlighter: "auto", editor: "nvim" },
      { pager: "moor", highlighter: "bat --color=always" },
    );
    expect(tools).toEqual({ pager: "moor", highlighter: "bat --color=always", editor: "nvim" });
    expect(effectiveTools({ pager: "less" }, { pager: "moor" }).pager).toBe("less");
    expect(effectiveTools({ editor: " auto" }, { editor: "nano" }).editor).toBe("nano");
  });

  it("follows Debian's batcat only when Auto found it", () => {
    expect(resolveBat("  bat --paging=always", "batcat --color=always")).toBe("  batcat --paging=always");
    expect(resolveBat("bat", "bat --color=always")).toBe("bat");
    expect(resolveBat("battery", "batcat x")).toBe("battery");
  });
});
