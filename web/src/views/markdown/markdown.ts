//! Markdown to HTML for the native reader:
//! CommonMark with GFM tables, strikethrough, autolinks and task lists, plus GitHub
//! style heading anchors. The HTML is not yet safe: `MarkdownPreview` sanitizes it and
//! decides what links and images may reach.

import MarkdownIt from "markdown-it";
import { resolveRelative } from "../readers/targets";

const renderer = createRenderer({ html: true, linkify: true });
/** For prompts: an agent reads their tags and line breaks, so both stay visible. */
const verbatimRenderer = createRenderer({ html: false, breaks: true, linkify: true });

function createRenderer(options: { html: boolean; breaks?: boolean; linkify: boolean }) {
  const renderer = new MarkdownIt(options);

  /** `[ ]` / `[x]` at the start of a list item becomes a task marker the preview draws. */
  renderer.core.ruler.push("slop_tasks", (state) => {
    const tokens = state.tokens;
    for (let i = 2; i < tokens.length; i++) {
      const inline = tokens[i]!;
      if (
        inline.type !== "inline" ||
        tokens[i - 1]!.type !== "paragraph_open" ||
        tokens[i - 2]!.type !== "list_item_open"
      )
        continue;
      const first = inline.children?.[0];
      const mark = first?.type === "text" ? /^\[([ xX])\][ \t]/.exec(first.content) : null;
      if (!first || !mark) continue;
      first.content = first.content.slice(mark[0].length);
      const marker = new state.Token("html_inline", "", 0);
      marker.content = `<span data-task="${mark[1] === " " ? "open" : "done"}"></span>`;
      inline.children!.unshift(marker);
      tokens[i - 2]!.attrJoin("data-task-item", "");
    }
  });

  /** Heading ids as GitHub makes them, so `#section` links in READMEs land. */
  renderer.core.ruler.push("slop_anchors", (state) => {
    const used = new Map<string, number>();
    state.tokens.forEach((token, index) => {
      if (token.type !== "heading_open") return;
      const base = headingSlug(state.tokens[index + 1]?.children?.map((child) => child.content).join("") ?? "");
      if (!base) return;
      const count = used.get(base) ?? 0;
      used.set(base, count + 1);
      token.attrSet("id", count ? `${base}-${count}` : base);
    });
  });

  /** Table alignment as the `align` attribute: the preview drops every `style`. */
  renderer.core.ruler.push("slop_align", (state) => {
    for (const token of state.tokens) {
      if (token.type !== "th_open" && token.type !== "td_open") continue;
      const align = /text-align:\s*(left|center|right)/.exec(String(token.attrGet("style") ?? ""))?.[1];
      if (!align) continue;
      token.attrs = (token.attrs ?? []).filter(([name]) => name !== "style");
      token.attrSet("align", align);
    }
  });

  /** Fences say their language in a data attribute: page classes are not the document's. */
  renderer.renderer.rules.fence = (tokens, index) => {
    const token = tokens[index]!;
    const language = token.info.trim().split(/\s+/, 1)[0] ?? "";
    const attribute = language ? ` data-lang="${renderer.utils.escapeHtml(language)}"` : "";
    return `<pre${attribute}><code>${renderer.utils.escapeHtml(token.content)}</code></pre>\n`;
  };
  return renderer;
}

export function headingSlug(text: string): string {
  return text
    .trim()
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s_-]/gu, "")
    .replace(/\s/g, "-");
}

export function renderMarkdown(text: string, verbatim = false): string {
  return (verbatim ? verbatimRenderer : renderer).render(text);
}

/** Where a document's link or image points. */
export type Reference =
  | { kind: "anchor"; id: string }
  | { kind: "external"; url: string }
  | { kind: "local"; path: string; line?: number }
  | { kind: "none" };

/**
 * Classify a link or image source against the document's checkout-relative path.
 * Local paths stay inside the checkout: a leading `/`
 * means its root, and `..` past it is refused. The daemon enforces the root again.
 */
export function resolveReference(documentPath: string, source: string, image = false): Reference {
  source = source.trim();
  if (!source) return { kind: "none" };
  if (source.startsWith("#")) return image ? { kind: "none" } : { kind: "anchor", id: decode(source.slice(1)) ?? "" };
  if (/^[a-z][a-z\d+.-]*:/i.test(source) || source.startsWith("//")) {
    // Images load only from the checkout: a web address could be the daemon's own
    // `/api` route riding the browser cookie, or a tracker.
    const external = !image && /^(?:https?:|mailto:)/i.test(source);
    return external ? { kind: "external", url: source } : { kind: "none" };
  }
  const end = source.search(/[?#]/);
  const name = decode(end < 0 ? source : source.slice(0, end));
  if (!name || name.includes("\0")) return { kind: "none" };
  const fragment = end >= 0 && source[end] === "#" ? source.slice(end + 1) : "";
  const directory = name.startsWith("/") ? "" : documentPath.split("/").slice(0, -1).join("/");
  const path = resolveRelative(directory, name);
  if (!path) return { kind: "none" };
  const line = /^L(\d+)(?:-L?\d+)?$/.exec(fragment)?.[1];
  return line && !image ? { kind: "local", path, line: Number(line) } : { kind: "local", path };
}

function decode(value: string): string | undefined {
  try {
    return decodeURIComponent(value);
  } catch {
    return undefined;
  }
}
