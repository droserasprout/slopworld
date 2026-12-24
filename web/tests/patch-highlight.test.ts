import { EditorState } from "@codemirror/state";
import { describe, expect, it } from "vitest";
import { findLanguage } from "../src/views/readers/codeHighlight";
import { parsePatch } from "../src/views/readers/patch";
import { sectionTokens } from "../src/views/readers/patchHighlight";

const patchOf = (...lines: string[]) => {
  const state = EditorState.create({ doc: lines.join("\n") });
  return { state, patch: parsePatch(state.doc.iterLines()) };
};

/** `class:text` for every token of the patch's sections, by each section's own grammar. */
async function colors(...lines: string[]) {
  const { state, patch } = patchOf(...lines);
  const found: string[] = [];
  for (const section of patch.sections) {
    const support = await findLanguage({ path: section.path })!.load();
    for (const { from, to, classes } of sectionTokens(state, patch, section, support))
      found.push(`${classes.replace("tok-", "")}:${state.sliceDoc(from, to)}`);
  }
  return found;
}

describe("patches", () => {
  it("tell file headers from changed lines that look like them", () => {
    const { patch } = patchOf(
      "diff --git a/q.sql b/q.sql",
      "--- a/q.sql",
      "+++ b/q.sql",
      "@@ -1,2 +1,2 @@",
      "--- old comment",
      "+++ odd",
      "",
      "\\ No newline at end of file",
      "diff --git a/x.rs b/x.rs",
      "deleted file mode 100644",
      "--- a/x.rs",
      "+++ /dev/null",
      "@@ -1 +0,0 @@",
      "-fn x() {}",
      "",
    );
    expect(patch.lines.map((line) => line.kind).join(" ")).toBe(
      "header header header hunk deleted added context note header header header header hunk deleted context",
    );
    expect(patch.sections.map((section) => section.path)).toEqual(["b/q.sql", "a/x.rs"]);
  });

  it("read quoted and spaced names, and a merge's combined markers", () => {
    const { patch } = patchOf(
      "diff --cc x",
      "--- a/my file.ts\t",
      '+++ "b/\\303\\251.ts"',
      "@@@ -1,2 -1,2 +1,2 @@@",
      "  same",
      "- one",
      " -two",
      "++both",
    );
    expect(patch.sections).toMatchObject([{ path: "b/\\303\\251.ts", markers: 2 }]);
    expect(patch.lines.slice(4).map((line) => line.kind)).toEqual(["context", "deleted", "deleted", "added"]);
  });

  it("cut a long hunk into sections that cover it", () => {
    const { patch } = patchOf("+++ b/a.ts", "@@ -0,0 +1,7000 @@", ...Array.from({ length: 7000 }, () => "+x;"));
    expect(patch.sections.length).toBe(3);
    expect(patch.sections[0]!.first).toBe(2);
    expect(patch.sections.at(-1)!.end).toBe(7002);
    for (const [index, section] of patch.sections.slice(1).entries())
      expect(section.first).toBe(patch.sections[index]!.end);
  });

  it("color each file's code in its own language", async () => {
    expect(
      await colors(
        "diff --git a/a.rs b/a.rs",
        "--- a/a.rs",
        "+++ b/a.rs",
        "@@ -1,2 +1,2 @@",
        " let a = 1;",
        '-let b = "old";',
        '+let b = "new";',
        "diff --git a/b.py b/b.py",
        "--- a/b.py",
        "+++ b/b.py",
        "@@ -1 +1 @@",
        "+# let it be",
      ),
    ).toEqual([
      "keyword:let",
      "literal:1",
      "keyword:let",
      'string:"old"',
      "keyword:let",
      'string:"new"',
      "comment:# let it be",
    ]);
  });

  it("parse the old and new sides apart and keep markers out of multi-line tokens", async () => {
    expect(
      await colors("+++ b/a.ts", "@@ -1,3 +1,3 @@", "-/* old", "+/* new", "  * more */", "-return 1", "+return 2"),
    ).toEqual([
      "comment:/* old",
      "comment:/* new",
      "comment: * more */",
      "keyword:return",
      "literal:1",
      "keyword:return",
      "literal:2",
    ]);
  });

  it("color a PHP hunk that lacks the opening tag", async () => {
    expect(await colors("+++ b/a.php", "@@ -9 +9 @@", "+return 'x';")).toEqual(["keyword:return", "string:'x'"]);
  });
});
