import { describe, expect, it } from "vitest";
import { restartable } from "../src/views/readers/hostReaders";

describe("reader restart", () => {
  it("restarts pagers on a checkout file and diffs that kept their Git command, never editors", () => {
    const pager = { reader: "files", session: "s1", intent: "view", scope: "k", path: "a.ts" };
    expect(restartable(pager)).toBe(true);
    expect(restartable({ ...pager, intent: "search", reader: "search" })).toBe(true);
    expect(restartable({ ...pager, path: "" })).toBe(false);
    expect(restartable({ ...pager, intent: "edit" })).toBe(false);
    expect(restartable({ ...pager, session: "" })).toBe(false);
    // A diff opened before its command was recorded cannot be rebuilt.
    expect(restartable({ reader: "files", session: "d1", intent: "diff", scope: "k", path: "" })).toBe(false);
    expect(
      restartable({ reader: "files", session: "d1", intent: "diff", scope: "k", path: "", diff: "git diff" }),
    ).toBe(true);
  });
});
