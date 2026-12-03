//! Markdown uses text nodes and explicit actions for links and scoped local images.

import { createMemo, For, Match, Show, Switch } from "solid-js";
import { Dynamic } from "@solidjs/web";
import { useApp } from "../../app/context";
import { isImage, type FileTarget } from "../../app/services/files";
import { InlineImage } from "../readers/ReaderImage";
import { openReader, resolveRelative } from "../readers/targets";
import { parseMarkdown, type Block } from "./markdown";
import "./markdown.css";

interface DocumentProps {
  target: FileTarget;
  source: string;
}

const inline = /(!?)\[([^\]\n]*)\]\(<?([^\s)<>]+)>?(?:\s+"[^"]*")?\)|`([^`\n]+)`|\*\*([^*\n]+)\*\*|\*([^*\n]+)\*|~~([^~\n]+)~~|<((?:https?:\/\/)[^<>\s]+)>|(?: {2,}|\\)\n/g;
const headings = ["h1", "h2", "h3", "h4", "h5", "h6"] as const;

function relativeTarget(file: FileTarget, href: string): FileTarget | undefined {
  if (/^[a-z][a-z\d+.-]*:/i.test(href) || href.startsWith("/") || href.startsWith("#")) return;
  try {
    const name = decodeURIComponent(href.split(/[?#]/, 1)[0] ?? "");
    if (!name || name.startsWith("/") || name.includes("\0")) return;
    const path = resolveRelative(file.path.split("/").slice(0, -1).join("/"), name);
    if (path) return { scope: file.scope, path };
  } catch {
    // Malformed escapes are displayed as text.
  }
}

function Inline(props: DocumentProps & { text: string }) {
  const app = useApp();
  const pieces = createMemo(() => {
    const text = props.text.replace(/<!--[^]*?-->/g, "");
    const segments: { plain?: string; style?: RegExpMatchArray }[] = [];
    let offset = 0;
    for (const match of text.matchAll(inline)) {
      if (offset < match.index) segments.push({ plain: text.slice(offset, match.index).replaceAll("\n", " ") });
      segments.push({ style: match });
      offset = match.index + match[0].length;
    }
    if (offset < text.length) segments.push({ plain: text.slice(offset).replaceAll("\n", " ") });
    return segments;
  });
  return <For each={pieces()}>{({ plain, style }) => {
    if (!style) return plain;
    const [, image, title, url, code, strong, emphasis, strike, auto] = style;
    if (code) return <code>{code}</code>;
    if (strong) return <strong>{strong}</strong>;
    if (emphasis) return <em>{emphasis}</em>;
    if (strike) return <del>{strike}</del>;
    const href = url ?? auto;
    if (!href) return <br />;
    const target = relativeTarget(props.target, href);
    if (image) return target && isImage(target.path) ? <InlineImage target={target} alt={title ?? ""} /> : <span>{title}</span>;
    if (target) return <button type="button" class="markdown-link"
      onClick={() => openReader(app, target, undefined, props.source)}>{title}</button>;
    if (/^https?:\/\//i.test(href)) return <a href={href} target="_blank" rel="noopener noreferrer">{title ?? href}</a>;
    return title ?? href;
  }}</For>;
}

function Blocks(props: DocumentProps & { blocks: Block[] }) {
  return <For each={props.blocks}>{(block) => (
    <Switch>
      <Match when={block.kind === "heading" && block}>
        {(value) => <Dynamic component={headings[(value().level ?? 1) - 1]!}><Inline {...props} text={value().text} /></Dynamic>}
      </Match>
      <Match when={block.kind === "paragraph" && block}>
        {(value) => <p><Inline {...props} text={value().text} /></p>}
      </Match>
      <Match when={block.kind === "code" && block}>
        {(value) => <pre><code>{value().text}</code></pre>}
      </Match>
      <Match when={block.kind === "quote" && block}>
        {(value) => <blockquote><Blocks {...props} blocks={value().children} /></blockquote>}
      </Match>
      <Match when={block.kind === "list" && block}>
        {(value) => (
          <Dynamic component={value().ordered ? "ol" : "ul"}>
            <For each={value().items}>{(item) => <li><Blocks {...props} blocks={item} /></li>}</For>
          </Dynamic>
        )}
      </Match>
      <Match when={block.kind === "table" && block}>
        {(value) => (
          <table>
            <thead><tr><For each={value().headers}>{(cell) => <th><Inline {...props} text={cell} /></th>}</For></tr></thead>
            <tbody><For each={value().rows}>{(row) => <tr>
              <For each={row}>{(cell) => <td><Inline {...props} text={cell} /></td>}</For>
            </tr>}</For></tbody>
          </table>
        )}
      </Match>
      <Match when={block.kind === "rule"}><hr /></Match>
    </Switch>
  )}</For>;
}

export function MarkdownPreview(props: DocumentProps & { text: string }) {
  const blocks = createMemo(() => parseMarkdown(props.text));
  return <article class="markdown-reader">
    <Show when={blocks().length}><Blocks target={props.target} source={props.source} blocks={blocks()} /></Show>
  </article>;
}
