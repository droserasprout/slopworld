//! CodeMirror's look in the app's tokens. A theme, not stylesheet overrides: CodeMirror
//! ranks themes above its base styles, whose light/dark variants otherwise win on
//! specificity (a lavender selection, white search fields).

import { EditorView } from "@codemirror/view";
import type { Appearance } from "../../ui/themes/themes";

const mix = (color: string, percent: number) => `color-mix(in srgb, ${color} ${percent}%, transparent)`;

const control = {
  font: "inherit",
  fontSize: "var(--text-sm)",
  color: "var(--fg)",
  border: "1px solid var(--line)",
  borderRadius: "var(--radius-sm)",
  padding: "2px 8px",
  margin: "0 4px 0 0",
  verticalAlign: "middle",
};

/** The theme for a slot; the slot also picks CodeMirror's own light or dark fallbacks. */
export function codeTheme(slot: Appearance) {
  const dark = slot === "dark";
  return EditorView.theme(
    {
      "&": { color: "var(--fg)", backgroundColor: "transparent", height: "100%" },
      "&.cm-focused": { outline: "none" },
      ".cm-scroller": { fontFamily: "var(--font-mono)" },
      ".cm-content": { caretColor: "var(--fg)" },
      ".cm-cursor, .cm-dropCursor": { borderLeftColor: "var(--fg)" },
      "&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-selectionBackground, .cm-content ::selection":
        { backgroundColor: "var(--selection)" },
      ".cm-gutters": {
        backgroundColor: "var(--surface-2)",
        color: "var(--fg-muted)",
        border: "none",
        borderRight: "1px solid var(--line)",
      },
      ".cm-activeLine, .cm-activeLineGutter": { backgroundColor: mix("var(--surface-3)", 60) },
      // After the active line, which would otherwise hide what kind of line the cursor is on.
      ".cm-patch-added": { backgroundColor: mix("var(--working)", 14) },
      ".cm-patch-deleted": { backgroundColor: mix("var(--danger)", 14) },
      ".cm-patch-header": { color: "var(--fg-muted)" },
      ".cm-patch-hunk": { color: "var(--accent-2)" },
      ".cm-foldPlaceholder": { backgroundColor: "var(--surface-3)", color: "var(--fg-muted)", border: "none" },
      ".cm-searchMatch": {
        backgroundColor: mix("var(--warning)", 25),
        outline: `1px solid ${mix("var(--warning)", 60)}`,
      },
      ".cm-searchMatch.cm-searchMatch-selected": { backgroundColor: mix("var(--accent)", 35) },
      ".cm-selectionMatch": { backgroundColor: mix("var(--accent)", 15) },
      "&.cm-focused .cm-matchingBracket": { backgroundColor: mix("var(--accent)", 30), outline: "none" },
      "&.cm-focused .cm-nonmatchingBracket": { backgroundColor: mix("var(--danger)", 30) },
      ".cm-tooltip": { backgroundColor: "var(--surface-2)", color: "var(--fg)", border: "1px solid var(--line)" },
      ".cm-panels": { backgroundColor: "var(--surface-2)", color: "var(--fg)" },
      ".cm-panels.cm-panels-top": { borderBottom: "1px solid var(--line)" },
      ".cm-panels.cm-panels-bottom": { borderTop: "1px solid var(--line)" },
      ".cm-panel.cm-search": { padding: "6px 28px 6px 8px", fontSize: "var(--text-sm)" },
      ".cm-panel.cm-search label": {
        display: "inline-flex",
        alignItems: "center",
        gap: "4px",
        margin: "0 8px 0 4px",
        fontSize: "var(--text-sm)",
        verticalAlign: "middle",
      },
      ".cm-panel.cm-search input[type=checkbox]": {
        accentColor: "var(--accent)",
        width: "13px",
        height: "13px",
        margin: "0",
      },
      ".cm-panel.cm-search [name=close]": { color: "var(--fg-muted)", fontSize: "16px", top: "4px", right: "6px" },
      ".cm-textfield": { ...control, backgroundColor: "var(--bg)", outline: "none" },
      ".cm-textfield:focus": { borderColor: "var(--accent)" },
      ".cm-button": { ...control, backgroundColor: "var(--surface-3)", backgroundImage: "none", cursor: "pointer" },
      ".cm-button:hover": { borderColor: "var(--accent)" },
      ".cm-button:active": { backgroundImage: "none", backgroundColor: "var(--surface-1)" },
    },
    { dark },
  );
}
