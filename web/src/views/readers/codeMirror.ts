//! The lazily loaded CodeMirror widget. File I/O and pane lifetime belong to CodeView.

import { HighlightStyle, LanguageDescription, StreamLanguage, syntaxHighlighting } from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { diff } from "@codemirror/legacy-modes/mode/diff";
import { Compartment, EditorState } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
import { tags } from "@lezer/highlight";
import { basicSetup } from "codemirror";
import { baseName } from "../../app/services/files";

const colors = syntaxHighlighting(
  HighlightStyle.define([
    { tag: [tags.keyword, tags.operatorKeyword], color: "var(--accent-2)" },
    { tag: [tags.string, tags.inserted], color: "var(--accent)" },
    { tag: [tags.number, tags.bool, tags.literal], color: "var(--warning)" },
    { tag: [tags.typeName, tags.function(tags.variableName), tags.heading], color: "var(--idle)" },
    { tag: [tags.comment, tags.meta], color: "var(--fg-muted)" },
    { tag: [tags.deleted, tags.invalid], color: "var(--danger)" },
  ]),
);

export function mountCode(
  parent: HTMLElement,
  original: string,
  path: string,
  intent: string,
  changed: () => void,
  save: () => void,
) {
  const editable = intent === "edit";
  const language = new Compartment();
  const view = new EditorView({
    parent,
    doc: original,
    extensions: [
      EditorState.lineSeparator.of(original.includes("\r\n") && !/(?<!\r)\n/.test(original) ? "\r\n" : "\n"),
      EditorState.readOnly.of(!editable),
      EditorView.editable.of(editable),
      EditorView.contentAttributes.of({ "aria-label": path || "Git diff", tabindex: "0" }),
      keymap.of([
        {
          key: "Mod-s",
          run: () => {
            if (editable) save();
            return true;
          },
        },
      ]),
      basicSetup,
      colors,
      language.of(intent === "diff" ? StreamLanguage.define(diff) : []),
      EditorView.updateListener.of((update) => {
        if (update.docChanged) changed();
      }),
    ],
  });
  let alive = true;
  const syntax = intent === "diff" ? undefined : LanguageDescription.matchFilename(languages, baseName(path));
  if (syntax)
    void syntax
      .load()
      .then((support) => {
        if (alive) view.dispatch({ effects: language.reconfigure(support) });
      })
      .catch(() => {});
  return {
    text: () => view.state.sliceDoc(),
    jump(line: number) {
      if (!Number.isSafeInteger(line) || line < 1) return;
      const anchor = view.state.doc.line(Math.min(line, view.state.doc.lines)).from;
      view.dispatch({ selection: { anchor }, effects: EditorView.scrollIntoView(anchor, { y: "center" }) });
    },
    destroy() {
      alive = false;
      view.destroy();
    },
  };
}
