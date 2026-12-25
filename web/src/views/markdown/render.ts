//! Markdown text to safe DOM, and the steps every view runs over it: read-only task
//! boxes and lazily coloured fences. `MarkdownPreview` (files) and `MarkdownText`
//! (board cards, comments and Library prompts) each decide what links and images may reach.

import { noteFailedImport } from "../../app/bundleUpdates";
import { renderMarkdown } from "./markdown";
import { sanitizeMarkdown } from "./sanitize";

/** `verbatim` shows HTML tags as text and keeps every line break. */
export function markdownFragment(text: string, verbatim = false): DocumentFragment | string {
  return sanitizeMarkdown(renderMarkdown(text, verbatim));
}

/** `[ ]` / `[x]` markers from the parser become read-only checkboxes. */
export function drawTasks(root: HTMLElement): void {
  for (const marker of root.querySelectorAll<HTMLElement>("span[data-task]")) {
    const box = document.createElement("input");
    box.type = "checkbox";
    box.disabled = true;
    box.checked = marker.dataset.task === "done";
    box.className = "markdown-task";
    marker.replaceWith(box);
  }
}

/** Color fenced blocks that name a language, with the code panes' grammars and colors. */
export function highlightCode(root: HTMLElement): () => void {
  let live = true;
  const blocks = [...root.querySelectorAll<HTMLElement>("pre[data-lang] > code")];
  if (blocks.length)
    void import("../readers/codeHighlight").then(({ highlightFence }) => {
      for (const block of blocks) {
        const code = (block.textContent ?? "").replace(/\n$/, "");
        // Uncoloured code is still readable; a grammar lost to a client update offers the reload.
        void highlightFence(code, block.parentElement!.dataset.lang!).then((colored) => {
          if (live && colored) block.replaceChildren(colored);
        }, noteFailedImport);
      }
    }, noteFailedImport);
  return () => {
    live = false;
  };
}
