import { describe, expect, it } from "vitest";
import type { BrowseScope } from "../src/app/services/projects";
import { diffSide, readerAction, readerStatus, soleMainCheckout } from "../src/views/readers/readerStatus";

const scope = (worktree: string, name: string, projectId = "p1"): BrowseScope => ({
  key: `${projectId}:${worktree}`,
  project: "Demo",
  projectId,
  worktree,
  name,
  label: worktree === "main" ? "Demo" : `Demo / ${name}`,
  root: worktree === "main" ? "/src/demo" : `/wt/${name}`,
  branch: "",
});
const main = scope("main", "Main checkout");
const feature = scope("w1", "feature");

describe("readerStatus", () => {
  it("names the file and its place in a worktree, never the pane label", () => {
    const status = readerStatus(
      "code",
      { source: "files", intent: "view", path: "src/app.ts", label: "view-app.ts" },
      { scope: feature },
    )!;
    expect(status).toMatchObject({
      action: "view",
      icon: "eye",
      title: "app.ts",
      context: "feature · src/app.ts",
      mainRoot: false,
    });
    expect(status.tooltip).toBe("app.ts\n/wt/feature/src/app.ts\nDemo · feature");
  });

  it("marks the main checkout only when another checkout of the project is shown", () => {
    const props = { source: "files", intent: "edit", path: "README.md" };
    expect(readerStatus("code", props, { scope: main, soleMain: true })).toMatchObject({
      action: "edit",
      icon: "edit",
      title: "README.md",
      context: "README.md",
      mainRoot: false,
    });
    expect(readerStatus("code", props, { scope: main, soleMain: false })).toMatchObject({ mainRoot: true });
    expect(readerStatus("code", props, { scope: main })!.tooltip).toContain("Demo · Main worktree");
  });

  it("calls a whole-checkout diff Working changes and names only the checkout", () => {
    expect(
      readerStatus("code", { source: "files", intent: "diff", path: "", label: "diff" }, { scope: feature }),
    ).toMatchObject({ action: "diff", icon: "diff", title: "Working changes", context: "feature" });
    expect(
      readerStatus(
        "code",
        { source: "files", intent: "diff", path: "lib/x.rs", label: "unstaged-x.rs" },
        { scope: feature },
      ),
    ).toMatchObject({ title: "x.rs", context: "feature" });
  });

  it("says which side a diff shows without repeating the file's name", () => {
    expect(diffSide({ path: "lib/x.rs", label: "unstaged-x.rs" })).toBe("unstaged");
    expect(diffSide({ path: "lib/x.rs", label: "diff-x.rs" })).toBe("");
    expect(diffSide({ path: "", label: "diff" })).toBe("");
    expect(diffSide({ path: "", label: "committed-main" })).toBe("committed-main");
  });

  it("falls back to the reader kind without a path, and keeps native readers' own icons", () => {
    expect(readerStatus("code", { source: "files", intent: "edit" })!.title).toBe("Editor");
    expect(readerStatus("code", { source: "search", intent: "view" })!.title).toBe("File viewer");
    expect(readerStatus("reader", { path: "docs/a.png" }, { scope: main })).toMatchObject({
      action: "view",
      icon: "image_preview",
      title: "a.png",
    });
    expect(readerStatus("reader", { path: "docs/a.md" })!.icon).toBe("markdown_preview");
  });

  it("leaves non-reader panes to their views", () => {
    expect(readerAction("terminal", { session: "agent" })).toBeNull();
    expect(readerAction("terminal", { session: "old-pager", reader: "files", intent: "view" })).toBeNull();
    expect(readerStatus("board", {})).toBeNull();
  });
});

describe("soleMainCheckout", () => {
  it("is true only when the project's shown checkouts are all its main one", () => {
    expect(soleMainCheckout(main, [main])).toBe(true);
    expect(soleMainCheckout(main, [main, feature])).toBe(false);
    // Another project's checkouts don't count.
    expect(soleMainCheckout(main, [main, scope("w9", "other", "p2")])).toBe(true);
    expect(soleMainCheckout(main, [])).toBe(false);
    expect(soleMainCheckout(undefined, [main])).toBe(false);
  });
});
