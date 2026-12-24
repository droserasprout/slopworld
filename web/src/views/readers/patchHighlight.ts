//! Colors for a diff pane: added and deleted lines by background, and the code in them
//! by the grammar of the file each hunk belongs to.

import type { LanguageDescription, LanguageSupport } from "@codemirror/language";
import { type EditorState, type Extension, RangeSet, StateEffect } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, ViewPlugin, type ViewUpdate } from "@codemirror/view";
import { highlightTree } from "@lezer/highlight";
import { noteFailedImport } from "../../app/bundleUpdates";
import { codeHighlighter, findLanguage } from "./codeHighlight";
import { type Patch, type PatchLineKind, type PatchSection, parsePatch } from "./patch";

/** One long line cannot be cut like a long hunk: past this it stays uncolored. */
const PARSE_LIMIT = 1024 * 1024;

interface Token {
  readonly from: number;
  readonly to: number;
  readonly classes: string;
}

/**
 * A section's tokens at document offsets. The old and the new code are parsed apart, each
 * with the unchanged lines around it: interleaved, they are not valid code in any language.
 */
export function sectionTokens(
  state: EditorState,
  patch: Patch,
  section: PatchSection,
  support: LanguageSupport,
): Token[] {
  if (section.to - section.from > PARSE_LIMIT) return [];
  const lines = patch.lines.slice(section.first, section.end);
  const side = (changed: "added" | "deleted"): Token[] => {
    // A hunk rarely includes the opening tag, without which PHP parses as plain HTML.
    let code = support.language.name === "php" ? "<?php\n" : "";
    const pieces: { at: number; from: number; to: number; shown: boolean }[] = [];
    for (const { from, to, kind } of lines) {
      if (kind !== changed && kind !== "context") continue;
      const start = Math.min(from + section.markers, to);
      // Unchanged lines are in both sides; the new one colors them.
      pieces.push({ at: code.length, from: start, to, shown: kind === changed || changed === "added" });
      code += `${state.sliceDoc(start, to)}\n`;
    }
    const tokens: Token[] = [];
    let next = 0;
    highlightTree(support.language.parser.parse(code), codeHighlighter, (from, to, classes) => {
      const end = (piece: (typeof pieces)[number]) => piece.at + piece.to - piece.from;
      while (next < pieces.length && end(pieces[next]!) <= from) next++;
      // A token over several lines, such as a block comment, is one mark on each.
      for (let index = next; index < pieces.length && pieces[index]!.at < to; index++) {
        const piece = pieces[index]!;
        const start = Math.max(from, piece.at);
        const stop = Math.min(to, end(piece));
        if (piece.shown && start < stop)
          tokens.push({ from: piece.from + start - piece.at, to: piece.from + stop - piece.at, classes });
      }
    });
    return tokens;
  };
  const deleted = lines.some((line) => line.kind === "deleted") ? side("deleted") : [];
  return [...side("added"), ...deleted].sort((a, b) => a.from - b.from);
}

const lineStyles: Partial<Record<PatchLineKind, Decoration>> = {
  header: Decoration.line({ class: "cm-patch-header" }),
  hunk: Decoration.line({ class: "cm-patch-hunk" }),
  added: Decoration.line({ class: "cm-patch-added" }),
  deleted: Decoration.line({ class: "cm-patch-deleted" }),
  note: Decoration.line({ class: "cm-patch-hunk" }),
};

const grammarLoaded = StateEffect.define<null>();

/** Colors the sections on screen, loading their grammars as they come into view. */
class PatchColors {
  decorations: DecorationSet = Decoration.none;
  private readonly done = new Map<PatchSection, DecorationSet>();
  private readonly languages = new Map<string, LanguageDescription | null>();
  private readonly requested = new Set<LanguageDescription>();
  private alive = true;

  constructor(
    private readonly view: EditorView,
    private readonly patch: Patch,
  ) {
    this.decorations = this.visible();
  }

  update(update: ViewUpdate) {
    const loaded = update.transactions.some((tr) => tr.effects.some((effect) => effect.is(grammarLoaded)));
    if (update.viewportChanged || loaded) this.decorations = this.visible();
  }

  destroy() {
    this.alive = false;
  }

  private visible(): DecorationSet {
    const { from, to } = this.view.viewport;
    return RangeSet.join(
      this.patch.sections
        .filter((section) => section.from <= to && section.to >= from)
        .map((section) => this.colors(section)),
    );
  }

  private colors(section: PatchSection): DecorationSet {
    const done = this.done.get(section);
    if (done) return done;
    const support = this.grammar(section.path);
    if (!support) return Decoration.none;
    const marks = Decoration.set(
      sectionTokens(this.view.state, this.patch, section, support).map(({ from, to, classes }) =>
        Decoration.mark({ class: classes }).range(from, to),
      ),
    );
    this.done.set(section, marks);
    return marks;
  }

  /** The loaded grammar for a path; otherwise starts loading it, once. */
  private grammar(path: string): LanguageSupport | undefined {
    let language = this.languages.get(path);
    if (language === undefined) {
      language = findLanguage({ path });
      this.languages.set(path, language);
    }
    if (!language) return undefined;
    if (!language.support && !this.requested.has(language)) {
      this.requested.add(language);
      void language
        .load()
        .then(() => {
          if (this.alive) this.view.dispatch({ effects: grammarLoaded.of(null) });
        })
        // Uncolored text stays readable; a grammar lost to a client update offers the reload.
        .catch(noteFailedImport);
    }
    return language.support;
  }
}

/** The colors of a read-only pane whose document is `state`'s whole patch. */
export function patchHighlighting(state: EditorState): Extension {
  const patch = parsePatch(state.doc.iterLines());
  const lines = patch.lines.flatMap(({ from, kind }) => lineStyles[kind]?.range(from) ?? []);
  return [
    EditorView.decorations.of(Decoration.set(lines)),
    ViewPlugin.define((view) => new PatchColors(view, patch), { decorations: (colors) => colors.decorations }),
  ];
}
