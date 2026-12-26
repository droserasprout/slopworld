//! The lazily loaded CodeMirror widget. File I/O and pane lifetime belong to CodeView.

import { syntaxHighlighting } from "@codemirror/language";
import { openSearchPanel } from "@codemirror/search";
import { Compartment, EditorSelection, EditorState, type TransactionSpec } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
import { basicSetup } from "codemirror";
import { noteFailedImport } from "../../app/bundleUpdates";
import { appearance } from "../../ui/themes/themes";
import { codeHighlighter, findLanguage } from "./codeHighlight";
import { codeTheme } from "./codeTheme";
import { patchHighlighting } from "./patchHighlight";

/**
 * The one separator CodeMirror splits and joins on. With it set, other line breaks stay
 * characters of their line, so a file with mixed endings saves back byte for byte.
 */
export function lineSeparatorOf(text: string): "\r\n" | "\n" {
  return text.includes("\r\n") && !/(?<!\r)\n/.test(text) ? "\r\n" : "\n";
}

/**
 * Deletes the selection captured in `captured` from `current`, or nothing once the
 * document or the selection has moved on: an asynchronous Cut removes only what it copied.
 */
export function cutCaptured(captured: EditorState, current: EditorState): TransactionSpec | undefined {
  if (current.doc !== captured.doc || !current.selection.eq(captured.selection)) return undefined;
  return current.replaceSelection("");
}

export interface CodeOptions {
  readonly text: string;
  readonly path: string;
  readonly intent: string;
  readonly changed?: () => void;
  readonly save?: () => void;
  /** Restore a reloaded file's scroll position. */
  readonly scrollTop?: number;
  /** Restore a reloaded file's cursor, clamped to the new text. */
  readonly cursor?: Cursor;
}

export interface Cursor {
  readonly anchor: number;
  readonly head: number;
}

export function mountCode(parent: HTMLElement, options: CodeOptions) {
  const { text, path, intent } = options;
  const editable = intent === "edit";
  const language = new Compartment();
  const theme = new Compartment();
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
      theme.of(codeTheme(appearance.get())),
      syntaxHighlighting(codeHighlighter),
      language.of([]),
      EditorView.updateListener.of((update) => {
        if (update.docChanged) options.changed?.();
      }),
    ],
  });
  // After mounting, for the document as CodeMirror split it.
  if (intent === "diff") view.dispatch({ effects: language.reconfigure(patchHighlighting(view.state)) });
  if (options.cursor) {
    // Clamped to the document, which counts a CRLF break as one position.
    const clamp = (at: number) => Math.min(Math.max(0, at), view.state.doc.length);
    view.dispatch({ selection: EditorSelection.single(clamp(options.cursor.anchor), clamp(options.cursor.head)) });
  }
  let alive = true;
  // Follow the color mode while open: the slot sets CodeMirror's light or dark defaults.
  const offAppearance = appearance.subscribe((slot) => view.dispatch({ effects: theme.reconfigure(codeTheme(slot)) }));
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
      // Uncoloured text stays readable; a grammar lost to a client update offers the reload.
      .catch(noteFailedImport);
  return {
    editable,
    text: () => view.state.sliceDoc(),
    /** The selection captured for the clipboard and its guarded deletion. */
    selection() {
      const state = view.state;
      const text = state.selection.ranges
        .filter((range) => !range.empty)
        .map((range) => state.sliceDoc(range.from, range.to))
        .join(state.lineBreak);
      return {
        text,
        cut() {
          const spec = alive && editable ? cutCaptured(state, view.state) : undefined;
          if (!spec) return;
          view.dispatch(spec, { scrollIntoView: true, userEvent: "delete.cut" });
          view.focus();
        },
      };
    },
    selectAll() {
      view.dispatch({ selection: EditorSelection.single(0, view.state.doc.length) });
      view.focus();
    },
    /** Replace the selection, as typing or pasting would; nothing in a read-only pane. */
    replaceSelection(text: string) {
      if (!editable) return;
      view.dispatch(view.state.replaceSelection(text), { scrollIntoView: true, userEvent: "input.paste" });
      view.focus();
    },
    find() {
      openSearchPanel(view);
    },
    focused: () => view.hasFocus,
    focus: () => view.focus(),
    scrollTop: () => view.scrollDOM.scrollTop,
    cursor: (): Cursor => {
      const { anchor, head } = view.state.selection.main;
      return { anchor, head };
    },
    jump(line: number) {
      if (!Number.isSafeInteger(line) || line < 1) return;
      const anchor = view.state.doc.line(Math.min(line, view.state.doc.lines)).from;
      view.dispatch({ selection: { anchor }, effects: EditorView.scrollIntoView(anchor, { y: "center" }) });
    },
    destroy() {
      alive = false;
      offAppearance();
      view.destroy();
    },
  };
}
