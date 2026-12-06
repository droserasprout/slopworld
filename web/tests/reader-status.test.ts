import { describe, expect, it } from "vitest";
import type { BrowseScope } from "../src/app/services/projects";
import { readerAction, readerStatus, soleMainCheckout } from "../src/views/readers/readerStatus";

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
  it("names the file and its place in a worktree, never the session label", () => {
    const status = readerStatus(
      "terminal",
      { reader: "files", intent: "view", path: "src/app.ts", label: "view-app.ts", session: "shell-7" },
      { scope: feature, session: "shell-7" },
    )!;
    expect(status).toMatchObject({
      action: "view",
      icon: "eye",
      title: "app.ts",
      context: "feature · src/app.ts",
      mainRoot: false,
    });
    expect(status.tooltip).toBe("app.ts\n/wt/feature/src/app.ts\nDemo · feature\nSession: shell-7");
  });

  it("marks the main checkout only when another checkout of the project is shown", () => {
    const props = { reader: "files", intent: "edit", path: "README.md" };
    expect(readerStatus("terminal", props, { scope: main, soleMain: true })).toMatchObject({
      action: "edit",
      icon: "edit",
      title: "README.md",
      context: "README.md",
      mainRoot: false,
    });
    expect(readerStatus("terminal", props, { scope: main, soleMain: false })).toMatchObject({ mainRoot: true });
    expect(readerStatus("terminal", props, { scope: main })!.tooltip).toContain("Demo · Main worktree");
  });

  it("calls a whole-checkout diff Working changes and names only the checkout", () => {
    expect(
      readerStatus("terminal", { reader: "files", intent: "diff", path: "", label: "diff" }, { scope: feature }),
    ).toMatchObject({ action: "diff", icon: "diff", title: "Working changes", context: "feature" });
    expect(
      readerStatus(
        "terminal",
        { reader: "files", intent: "diff", path: "lib/x.rs", label: "unstaged-x.rs" },
        { scope: feature },
      ),
    ).toMatchObject({ title: "x.rs", context: "feature" });
  });

  it("falls back to the reader kind without a path, and keeps native readers' own icons", () => {
    expect(readerStatus("terminal", { reader: "files", intent: "edit" })!.title).toBe("Editor");
    expect(readerStatus("terminal", { reader: "search", intent: "search" })!.title).toBe("File viewer");
    expect(readerStatus("reader", { path: "docs/a.png" }, { scope: main })).toMatchObject({
      action: "view",
      icon: "image_preview",
      title: "a.png",
    });
    expect(readerStatus("reader", { path: "docs/a.md" })!.icon).toBe("markdown_preview");
  });

  it("leaves non-reader panes to their views", () => {
    expect(readerAction("terminal", { session: "agent" })).toBeNull();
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
