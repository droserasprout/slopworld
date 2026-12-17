import { EditorSelection, EditorState } from "@codemirror/state";
import { describe, expect, it } from "vitest";
import { cutCaptured, lineSeparatorOf } from "../src/views/readers/codeMirror";
import { Workspace } from "../src/workspace/workspace";

describe("code panes", () => {
  it("save back every line ending as it was, mixed endings included", () => {
    for (const text of ["a\r\nb\nc\rd\n", "a\r\nb\r\n", "x\ny\r\n", "plain\n", ""]) {
      const state = EditorState.create({
        doc: text,
        extensions: [EditorState.lineSeparator.of(lineSeparatorOf(text))],
      });
      expect(state.sliceDoc(), JSON.stringify(text)).toBe(text);
    }
    expect(lineSeparatorOf("a\r\nb\r\n")).toBe("\r\n");
    expect(lineSeparatorOf("a\r\nb\n")).toBe("\n");
  });

  it("cut only the selection captured for the clipboard, and only while it is unchanged", () => {
    const captured = EditorState.create({ doc: "alpha beta", selection: EditorSelection.single(0, 5) });
    const cut = (current: EditorState) => {
      const spec = cutCaptured(captured, current);
      return spec ? current.update(spec).state.sliceDoc() : undefined;
    };
    expect(cut(captured)).toBe(" beta");
    // The reader selected other text while the clipboard write was pending.
    expect(cut(captured.update({ selection: EditorSelection.single(6, 10) }).state)).toBeUndefined();
    // Or typed, leaving the same selection over a different document.
    expect(cut(captured.update({ changes: { from: 10, insert: "!" } }).state)).toBeUndefined();
  });

  it("never replace a pane holding unsaved work in place", () => {
    const workspace = new Workspace(() => true);
    const editor = workspace.open("code", { path: "a.ts", intent: "edit" });
    workspace.closeGuards.set(editor, () => false);
    const shown = workspace.replace(editor, "code", { path: "b.ts", intent: "view" });
    expect(shown).not.toBe(editor);
    workspace.focus(editor);
    const reused = workspace.show("code", { path: "c.ts", intent: "view" });
    expect(reused).not.toBe(editor);
    workspace.close(editor);
    const panes = JSON.stringify(workspace.layout.get());
    expect(panes).toContain('"a.ts"');
    workspace.closeGuards.delete(editor);
    expect(workspace.replace(editor, "code", { path: "d.ts", intent: "view" })).toBe(editor);
  });
});
