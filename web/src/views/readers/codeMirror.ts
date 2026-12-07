//! The lazily loaded CodeMirror widget. File I/O and pane lifetime belong to CodeView.

import { StreamLanguage, syntaxHighlighting } from "@codemirror/language";
import { diff } from "@codemirror/legacy-modes/mode/diff";
import { Compartment, EditorState } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
import { basicSetup } from "codemirror";
import { codeHighlighter, findLanguage } from "./codeHighlight";

/**
 * The one separator CodeMirror splits and joins on. With it set, other line breaks stay
 * characters of their line, so a file with mixed endings saves back byte for byte.
 */
export function lineSeparatorOf(text: string): "\r\n" | "\n" {
  return text.includes("\r\n") && !/(?<!\r)\n/.test(text) ? "\r\n" : "\n";
}

export interface CodeOptions {
  readonly text: string;
  readonly path: string;
  readonly intent: string;
  readonly changed?: () => void;
  readonly save?: () => void;
  /** Restore a reloaded file's scroll position. */
  readonly scrollTop?: number;
}

export function mountCode(parent: HTMLElement, options: CodeOptions) {
  const { text, path, intent } = options;
  const editable = intent === "edit";
  const language = new Compartment();
  const view = new EditorView({
    parent,
    doc: text,
    extensions: [
      EditorState.lineSeparator.of(lineSeparatorOf(text)),
      EditorState.readOnly.of(!editable),
      EditorView.editable.of(editable),
      EditorView.contentAttributes.of({ "aria-label": path || "Git diff", tabindex: "0" }),
      keymap.of([
        {
          key: "Mod-s",
          run: () => {
            if (editable) options.save?.();
            return true;
          },
        },
      ]),
      basicSetup,
      syntaxHighlighting(codeHighlighter),
      language.of(intent === "diff" ? StreamLanguage.define(diff) : []),
      EditorView.updateListener.of((update) => {
        if (update.docChanged) options.changed?.();
      }),
    ],
  });
  let alive = true;
  if (options.scrollTop) {
    const top = options.scrollTop;
    requestAnimationFrame(() => {
      if (alive) view.scrollDOM.scrollTop = top;
    });
  }
  const syntax = intent === "diff" ? null : findLanguage({ path });
  if (syntax)
    void syntax
      .load()
      .then((support) => {
        if (alive) view.dispatch({ effects: language.reconfigure(support) });
      })
      .catch(() => {});
  return {
    text: () => view.state.sliceDoc(),
    scrollTop: () => view.scrollDOM.scrollTop,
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
