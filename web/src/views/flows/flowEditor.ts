//! The lazily loaded flow editor: CodeMirror with Python highlighting and daemon diagnostics.
//!
//! One view shows either of a flow's two files, `NAME.star` or `NAME_test.star`; each keeps its
//! own state (text, selection, undo history) while the other is shown. `FlowLint` asks `check`
//! for diagnostics shortly after typing stops, sending both drafts, and shows the newest reply
//! only while the document is the one it checked; `recheck` checks again at once. The page model (`flowPage.ts`) owns saving,
//! the source's lifetime and which replies show.

import { python } from "@codemirror/lang-python";
import { syntaxHighlighting } from "@codemirror/language";
import { lintGutter, setDiagnostics } from "@codemirror/lint";
import { Compartment, EditorState, type Extension } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
import { basicSetup } from "codemirror";
import type { FlowDiagnostic } from "../../protocol/gen/slopworld_pb";
import { appearance } from "../../ui/themes/themes";
import { codeHighlighter } from "../readers/codeHighlight";
import { codeTheme } from "../readers/codeTheme";
import { type FlowFile, lintDiagnostics } from "./diagnostics";
import { FlowLint } from "./flowLint";
import type { FlowTexts } from "./flowPage";

/** Typing pauses this long before the daemon checks the draft. */
const CHECK_DELAY_MS = 600;

export interface FlowEditorOptions extends FlowTexts {
  /** The flow's name: diagnostics name their file by it. */
  readonly name: string;
  readonly file: FlowFile;
  readonly editable: boolean;
  /** Either file's text changed. */
  changed(): void;
  save(): void;
  /** What the page shows for both drafts now: a file brought on screen starts from these. */
  diagnostics(): readonly FlowDiagnostic[];
  /** Diagnostics for both drafts; null when the check failed (the page says why). */
  check(texts: FlowTexts): Promise<readonly FlowDiagnostic[] | null>;
}

export function mountFlowEditor(parent: HTMLElement, options: FlowEditorOptions) {
  const theme = new Compartment();
  let file = options.file;
  let alive = true;

  const extensions = (which: FlowFile): Extension[] => [
    EditorState.readOnly.of(!options.editable),
    EditorView.editable.of(options.editable),
    EditorView.contentAttributes.of({
      "aria-label": which === "test" ? `${options.name}_test.star` : `${options.name}.star`,
      tabindex: "0",
    }),
    keymap.of([
      {
        key: "Mod-s",
        run: () => {
          if (options.editable) options.save();
          return true;
        },
      },
    ]),
    basicSetup,
    theme.of(codeTheme(appearance.get())),
    syntaxHighlighting(codeHighlighter),
    python(),
    lintGutter(),
    EditorView.updateListener.of((update) => {
      if (!update.docChanged) return;
      lint.changed();
      options.changed();
    }),
  ];

  const states: Record<FlowFile, EditorState> = {
    flow: EditorState.create({ doc: options.text, extensions: extensions("flow") }),
    test: EditorState.create({ doc: options.testText, extensions: extensions("test") }),
  };
  const view = new EditorView({ parent, state: states[file] });
  // Checks send both drafts; the answer is placed in the file shown when the check started.
  const lint = new FlowLint(
    view,
    async (state) => {
      const which = file;
      const diagnostics = await options.check(texts());
      return diagnostics && alive ? lintDiagnostics(state.doc, diagnostics, options.name, which) : null;
    },
    CHECK_DELAY_MS,
  );
  lint.changed();
  const offAppearance = appearance.subscribe((slot) => view.dispatch({ effects: theme.reconfigure(codeTheme(slot)) }));

  /** Put the page's diagnostics into the file on screen. */
  function showDiagnostics(diagnostics: readonly FlowDiagnostic[]): void {
    if (!alive) return;
    view.dispatch(setDiagnostics(view.state, lintDiagnostics(view.state.doc, diagnostics, options.name, file)));
  }

  /** Both drafts: the shown file from the view, the other from its kept state. */
  function texts(): FlowTexts {
    states[file] = view.state;
    return { text: states.flow.doc.toString(), testText: states.test.doc.toString() };
  }

  return {
    texts,
    file: () => file,
    /** Show the other file, keeping this one's state for when it comes back. */
    show(next: FlowFile) {
      if (next === file || !alive) return;
      states[file] = view.state;
      file = next;
      view.setState(states[next]);
      // Its kept state holds diagnostics from when it was last shown.
      showDiagnostics(options.diagnostics());
      lint.now();
      // The kept state may predate a color-mode change.
      view.dispatch({ effects: theme.reconfigure(codeTheme(appearance.get())) });
      view.focus();
    },
    /** Replace both files with saved text, dropping undo history. */
    reset(next: FlowTexts) {
      if (!alive) return;
      states.flow = EditorState.create({ doc: next.text, extensions: extensions("flow") });
      states.test = EditorState.create({ doc: next.testText, extensions: extensions("test") });
      view.setState(states[file]);
      lint.changed();
    },
    showDiagnostics,
    /** Check again now, as after a save or a failed check. */
    recheck() {
      if (alive) lint.now();
    },
    jump(line: number) {
      if (!alive || !Number.isSafeInteger(line) || line < 1) return;
      const anchor = view.state.doc.line(Math.min(line, view.state.doc.lines)).from;
      view.dispatch({ selection: { anchor }, effects: EditorView.scrollIntoView(anchor, { y: "center" }) });
      view.focus();
    },
    focus() {
      view.focus();
    },
    destroy() {
      alive = false;
      lint.destroy();
      offAppearance();
      view.destroy();
    },
  };
}

export type FlowEditor = ReturnType<typeof mountFlowEditor>;
