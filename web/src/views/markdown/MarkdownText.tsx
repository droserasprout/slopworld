//! Compact Markdown for short texts outside a checkout: board card descriptions,
//! comments and Library prompts. Web and mail links open outside the app; nothing else in the text
//! navigates, and images never load (there is no checkout to read them from).

import type { JSX } from "@solidjs/web";
import { createEffect, onSettled, untrack } from "solid-js";
import { useApp } from "../../app/context";
import { openUrl } from "../../terminal/links";
import { showNotice } from "../../ui/kit/notice";
import { resolveReference } from "./markdown";
import { drawTasks, highlightCode, markdownFragment } from "./render";
import "./markdown.css";

export function MarkdownText(props: {
  text: string;
  class?: string;
  /** Show HTML tags as text and keep every line break; read once. */
  verbatim?: boolean;
}): JSX.Element {
  const app = useApp();
  const verbatim = untrack(() => props.verbatim);
  let root!: HTMLDivElement;
  let stopCode: (() => void) | undefined;

  createEffect(
    () => props.text,
    (text) => {
      stopCode?.();
      root.replaceChildren(markdownFragment(text, verbatim));
      drawTasks(root);
      inertImages(root);
      stopCode = highlightCode(root);
    },
  );
  onSettled(() => () => stopCode?.());

  /** The web address a link opens, if any. */
  const external = (link: Element): string | undefined => {
    const reference = resolveReference("", link.getAttribute("href") ?? "");
    return reference.kind === "external" ? reference.url : undefined;
  };

  function onClick(event: MouseEvent): void {
    const link = (event.target as Element | null)?.closest?.("a");
    if (!link || !root.contains(link)) return;
    event.preventDefault();
    // A link is not a click on what holds the text (the description opens its editor).
    event.stopPropagation();
    if (event.type !== "click" || event.button !== 0) return;
    const url = external(link);
    if (url) void openUrl(app.hub.transport.kind, url).catch(() => showNotice("Could not open the link", "danger"));
  }

  function onPointerOver(event: PointerEvent): void {
    const link = (event.target as Element | null)?.closest?.("a[href]");
    if (!link || link.hasAttribute("title")) return;
    link.setAttribute("title", external(link) ?? "Only web and mail links open from here");
  }

  return (
    <div
      class={["markdown-reader", "markdown-compact", props.class]}
      ref={root}
      onClick={onClick}
      onAuxClick={onClick}
      onPointerOver={onPointerOver}
    />
  );
}

/** Images show their alt text: card text has no checkout to load them from. */
function inertImages(root: HTMLElement): void {
  for (const image of root.querySelectorAll<HTMLImageElement>("img")) {
    const label = document.createElement("span");
    label.className = "markdown-image-missing";
    label.textContent = image.alt || "image";
    label.title = image.dataset.source ?? "";
    image.replaceWith(label);
  }
}
