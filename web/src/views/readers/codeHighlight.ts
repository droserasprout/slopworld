//! Browser syntax colors: one Lezer tag highlighter for CodeMirror panes and Markdown
//! fences. Loaded lazily with the language grammars.

import { LanguageDescription } from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { highlightCode, tagHighlighter, tags } from "@lezer/highlight";
import "./codeHighlight.css";

export const codeHighlighter = tagHighlighter([
  { tag: [tags.keyword, tags.operatorKeyword], class: "tok-keyword" },
  { tag: [tags.string, tags.inserted], class: "tok-string" },
  { tag: [tags.number, tags.bool, tags.literal], class: "tok-literal" },
  { tag: [tags.typeName, tags.function(tags.variableName), tags.heading], class: "tok-type" },
  { tag: [tags.comment, tags.meta], class: "tok-comment" },
  { tag: [tags.deleted, tags.invalid], class: "tok-deleted" },
]);

/** A grammar by file name, or by a fence's language name or extension. */
export function findLanguage(name: { path: string } | { fence: string }): LanguageDescription | null {
  if ("path" in name)
    return LanguageDescription.matchFilename(languages, name.path.slice(name.path.lastIndexOf("/") + 1));
  return (
    LanguageDescription.matchLanguageName(languages, name.fence, false) ??
    LanguageDescription.matchFilename(languages, `file.${name.fence}`)
  );
}

/** A colored copy of a fence's code, or undefined for an unknown language. */
export async function highlightFence(code: string, language: string): Promise<DocumentFragment | undefined> {
  const description = findLanguage({ fence: language });
  if (!description) return;
  const support = await description.load();
  const fragment = document.createDocumentFragment();
  highlightCode(
    code,
    support.language.parser.parse(code),
    codeHighlighter,
    (text, classes) => {
      if (!classes) {
        fragment.append(text);
        return;
      }
      const span = document.createElement("span");
      span.className = classes;
      span.textContent = text;
      fragment.append(span);
    },
    () => fragment.append("\n"),
  );
  return fragment;
}
