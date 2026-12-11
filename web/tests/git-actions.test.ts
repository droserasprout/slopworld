import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AppContext } from "../src/app/context";
import type { GitNode, GitRepo } from "../src/app/services/git";
import { changeTree, committedTree } from "../src/app/services/git";
import type { BrowseScope } from "../src/app/services/projects";
import type { GitFile, GitParent } from "../src/protocol/gen/slopworld_pb";

const ui = vi.hoisted(() => ({ fail: vi.fn(), showNotice: vi.fn(), promptText: vi.fn(), openFileView: vi.fn() }));
vi.mock("../src/ui/kit/failure", () => ({ fail: ui.fail }));
vi.mock("../src/ui/kit/notice", () => ({ showNotice: ui.showNotice }));
vi.mock("../src/ui/kit/prompts", () => ({ promptText: ui.promptText }));
vi.mock("../src/views/readers/targets", () => ({ openFileView: ui.openFileView }));

import { commitStaged, stageAll, unstageAll } from "../src/views/git/gitActions";
import { diffAll, diffCommitted, openFileDiff, openNodeDiff } from "../src/views/git/gitDiffs";

const scope = { key: "k", root: "/repo/sub", label: "repo" } as BrowseScope;
const file = (path: string, status: string, source?: string) => ({ path, status, source }) as GitFile;

function repository(files: GitFile[], parent?: Partial<GitParent>): GitRepo {
  const section = parent && committedTree({ name: "main", files: [], ...parent } as GitParent);
  return {
    scope,
    root: "/repo",
    changed: files.length,
    changes: new Map(files.map((each) => [`${each.status === "??" ? "?" : " "}${each.path}`, each])),
    sections: changeTree(files),
    parent: parent && {
      name: "main",
      mergeBase: "base",
      changes: new Map((parent.files ?? []).map((each) => [each.path, each])),
      section,
    },
  } as unknown as GitRepo;
}

let repo: GitRepo | undefined;
const mutate = vi.fn(async () => {});
const changedFile = vi.fn();
const app = { services: { git: { known: () => repo, mutate, changedFile } } } as unknown as AppContext;

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
/** The comparison the last opened diff asks for. */
const patch = () => JSON.parse(ui.openFileView.mock.lastCall![2].patch);
const props = () => ui.openFileView.mock.lastCall![2];
const find = (nodes: readonly GitNode[], rel: string): GitNode | undefined => {
  for (const node of nodes) {
    const found = node.rel === rel && !node.section ? node : find(node.kids, rel);
    if (found) return found;
  }
};

beforeEach(() => {
  vi.resetAllMocks();
  mutate.mockResolvedValue(undefined);
  repo = undefined;
});

describe("Git actions", () => {
  it("does nothing but say so without changes of the kind asked", () => {
    for (const current of [undefined, repository([])]) {
      repo = current;
      stageAll(app, scope);
      unstageAll(app, scope);
      commitStaged(app, scope);
    }
    repo = repository([file("a", " M"), file("new", "??")]);
    unstageAll(app, scope);
    commitStaged(app, scope);
    expect(ui.fail).toHaveBeenCalledTimes(8);
    expect(mutate).not.toHaveBeenCalled();
    expect(ui.promptText).not.toHaveBeenCalled();
  });

  it("announces success only once the daemon agrees", async () => {
    repo = repository([file("a", "M ")]);
    stageAll(app, scope);
    expect(ui.showNotice).not.toHaveBeenCalled();
    await settle();
    expect(mutate).toHaveBeenCalledWith(scope, { case: "stageAll", value: {} });
    expect(ui.showNotice).toHaveBeenCalledExactlyOnceWith("staged all changes", "success");

    const error = new Error("locked");
    mutate.mockRejectedValueOnce(error);
    unstageAll(app, scope);
    await settle();
    expect(ui.fail).toHaveBeenCalledExactlyOnceWith("Git", error);
    expect(ui.showNotice).toHaveBeenCalledOnce();
  });

  it("commits a trimmed message, unless the index emptied while it was typed", async () => {
    repo = repository([file("a", "M ")]);
    commitStaged(app, scope);
    const prompt = ui.promptText.mock.lastCall![0];
    expect(prompt.validate(" \n")).toBeTruthy();
    expect(prompt.validate("fix")).toBeNull();
    await prompt.submit("  fix \n");
    expect(mutate).toHaveBeenCalledExactlyOnceWith(scope, { case: "commit", value: "fix" });

    repo = repository([file("a", " M")]);
    await expect(prompt.submit("again")).rejects.toThrow("no staged changes");
    expect(mutate).toHaveBeenCalledOnce();
  });
});

describe("Git diffs", () => {
  it("a file's diff against HEAD includes a rename's source", () => {
    repo = repository([file("sub/new.ts", "R ", "old.ts")]);
    changedFile.mockReturnValue({ repo, rel: "sub/new.ts", file: file("sub/new.ts", "R ", "old.ts") });
    openFileDiff(app, { scope, path: "new.ts" });
    expect(patch()).toEqual({ mode: "working", paths: ["sub/new.ts", "old.ts"] });
    // The file menu takes checkout paths; the patch, repository ones.
    expect(props()).toMatchObject({ path: "new.ts", label: "diff-new.ts", root: "/repo", checkout: "/repo/sub" });

    changedFile.mockReturnValue({ repo, rel: "sub/x", file: file("sub/x", "??") });
    openFileDiff(app, { scope, path: "x" });
    expect(patch().mode).toBe("untracked");

    changedFile.mockReturnValue(undefined);
    openFileDiff(app, { scope, path: "dir/same" });
    expect(ui.fail).toHaveBeenCalledWith("Nothing to diff", "nothing to diff in same");
  });

  it("a row shows its own section's side", () => {
    repo = repository([file("sub/both", "MM"), file("sub/new", "??"), file("outside", " M")]);
    const [staged, unstaged] = repo.sections;
    openNodeDiff(app, repo, find([staged!], "sub/both")!);
    expect(patch()).toEqual({ mode: "staged", paths: ["sub/both"] });
    openNodeDiff(app, repo, find([unstaged!], "sub/both")!, true);
    expect(patch()).toEqual({ mode: "unstaged", paths: ["sub/both"] });
    expect(ui.openFileView.mock.lastCall![4]).toBe(true);
    openNodeDiff(app, repo, find([unstaged!], "sub/new")!);
    expect(patch().mode).toBe("untracked");
    openNodeDiff(app, repo, find([unstaged!], "sub")!);
    expect(patch()).toEqual({ mode: "unstaged", paths: ["sub"] });
    openNodeDiff(app, repo, find([unstaged!], "outside")!);
    expect(props().path).toBe("");
  });

  it("a row that is no longer changed opens nothing, nor does a section", () => {
    const before = repository([file("a", "M "), file("d/b", " M")]);
    const now = repository([file("a", " M")]);
    openNodeDiff(app, now, find(before.sections, "a")!);
    openNodeDiff(app, now, find(before.sections, "d")!);
    openNodeDiff(app, before, before.sections[0]!);
    // A section is silent; only the stale rows are reported.
    expect(ui.fail).toHaveBeenCalledTimes(2);
    expect(ui.openFileView).not.toHaveBeenCalled();
  });

  it("diffs the whole tree when anything changed", () => {
    diffAll(app, scope);
    repo = repository([]);
    diffAll(app, scope);
    expect(ui.fail).toHaveBeenCalledTimes(2);
    repo = repository([file("a", " M")]);
    diffAll(app, scope);
    expect(patch()).toEqual({ mode: "working", paths: [] });
  });

  it("diffs a branch from its merge base, whole or under a row", () => {
    repo = repository([], { files: [file("d/new", "R", "old"), file("x", "M")] });
    diffCommitted(app, scope);
    expect(patch()).toEqual({ mode: "committed", base: "base", paths: [] });
    openNodeDiff(app, repo, find([repo.parent!.section!], "d")!);
    expect(patch()).toEqual({ mode: "committed", base: "base", paths: ["d", "old"] });
    expect(props().label).toBe("committed-d");
  });

  it("says when a branch has nothing committed", () => {
    diffCommitted(app, scope);
    repo = repository([]);
    diffCommitted(app, scope);
    repo = repository([], { files: [] });
    diffCommitted(app, scope);
    expect(ui.fail.mock.calls.map(([, message]) => message)).toEqual([
      "nothing to diff",
      "nothing committed since the parent",
      "nothing committed since main",
    ]);
    expect(ui.openFileView).not.toHaveBeenCalled();
  });
});
