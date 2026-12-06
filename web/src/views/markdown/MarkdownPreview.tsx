//! Native Markdown reader. markdown-it builds the HTML and
//! DOMPurify keeps the display subset: no scripts, forms, styles or page classes.
//! Checkout images load through the daemon as the reader scrolls to them, data
//! images show as they are, and web images load lazily without a referrer. Links open checkout files in the reader, external pages
//! in the browser, and `#section` scrolls within the document.

import DOMPurify from "dompurify";
import { createEffect, onCleanup } from "solid-js";
import { type AppContext, useApp } from "../../app/context";
import { type FileTarget, isImage } from "../../app/services/files";
import { describeError } from "../../protocol/wire";
import { openUrl } from "../../terminal/links";
import { parseLine } from "../../terminal/sgr";
import { css, defaultTheme } from "../../terminal/theme";
import { showNotice } from "../../ui/kit/notice";
import { canView } from "../files/fileTypes";
import { imageUrl } from "../readers/ReaderImage";
import { openReader } from "../readers/targets";
import { renderMarkdown, resolveReference } from "./markdown";
import "./markdown.css";

/** Ids get this prefix so a heading named "body" cannot shadow a page global. */
const ID_PREFIX = "user-content-";
/** Checkout images loading at once. */
const IMAGE_CONCURRENCY = 2;

let purifier: ReturnType<typeof DOMPurify> | undefined;
function purify(): ReturnType<typeof DOMPurify> {
  if (purifier) return purifier;
  purifier = DOMPurify(window);
  // Sources move aside while the document is still inert, so the browser fetches
  // nothing before the preview has decided what each image may load.
  purifier.addHook("afterSanitizeAttributes", (node) => {
    if (node.nodeName !== "IMG") return;
    const source = node.getAttribute("src");
    node.removeAttribute("src");
    if (source) node.setAttribute("data-source", source);
  });
  return purifier;
}
const PURIFY_CONFIG = {
  RETURN_DOM_FRAGMENT: true as const,
  SANITIZE_NAMED_PROPS: true,
  FORBID_TAGS: [
    "style",
    "form",
    "input",
    "button",
    "select",
    "textarea",
    "video",
    "audio",
    "source",
    "picture",
    "track",
  ],
  FORBID_ATTR: ["style", "class", "srcset", "background", "poster", "action", "formaction"],
};

export type CodeHighlighter = (code: string, language: string) => Promise<string | undefined>;

interface PreviewProps {
  text: string;
  target: FileTarget;
  source: string;
  highlight?: CodeHighlighter;
}

export function MarkdownPreview(props: PreviewProps) {
  const app = useApp();
  let root!: HTMLElement;

  let stopImages: (() => void) | undefined;
  let stopCode: (() => void) | undefined;
  const paintCode = () => {
    stopCode?.();
    stopCode = props.highlight ? highlightCode(root, props.highlight) : undefined;
  };
  // The document is rebuilt only when its text or place changes: a rebuild drops the
  // reader's selection and scroll, so a new highlighter only recolours the fences.
  createEffect(
    () => [props.text, props.target.scope.key, props.target.path] as const,
    ([text]) => {
      stopImages?.();
      stopCode?.();
      root.replaceChildren(purify().sanitize(renderMarkdown(text), PURIFY_CONFIG) ?? "");
      drawTasks(root);
      stopImages = loadImages(app, root, props.target);
      paintCode();
    },
  );
  let painted = false;
  createEffect(
    () => props.highlight,
    () => {
      // The document effect painted the first highlighter itself.
      if (painted) paintCode();
      painted = true;
    },
  );

  function onClick(event: MouseEvent): void {
    const link = (event.target as Element | null)?.closest?.("a[href]");
    if (!link || !root.contains(link) || event.button !== 0) return;
    event.preventDefault();
    const reference = resolveReference(props.target.path, link.getAttribute("href") ?? "");
    if (reference.kind === "anchor") {
      const id = reference.id.startsWith(ID_PREFIX) ? reference.id : ID_PREFIX + reference.id;
      root.querySelector(`[id="${CSS.escape(id)}"], a[name="${CSS.escape(id)}"]`)?.scrollIntoView({
        // The OS "reduce motion" setting jumps instead.
        behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth",
        block: "start",
      });
    } else if (reference.kind === "external") {
      void openUrl(app.hub.transport.kind, reference.url).catch(() => showNotice("Could not open the link", "danger"));
    } else if (reference.kind === "local") {
      // Linked files stay in the checkout's reader; binaries have none.
      if (!canView(reference.path)) showNotice("Binary local links are not previewable", "danger");
      else openReader(app, { scope: props.target.scope, path: reference.path }, reference.line, props.source);
    }
  }

  function onPointerOver(event: PointerEvent): void {
    const link = (event.target as Element | null)?.closest?.("a[href]");
    if (!link || link.hasAttribute("title")) return;
    const reference = resolveReference(props.target.path, link.getAttribute("href") ?? "");
    const tip =
      reference.kind === "external"
        ? reference.url
        : reference.kind === "local"
          ? reference.path + (reference.line ? `:${reference.line}` : "")
          : reference.kind === "anchor"
            ? ""
            : "This link does not lead anywhere the reader can open";
    if (tip) link.setAttribute("title", tip);
  }

  onCleanup(() => {
    stopImages?.();
    stopCode?.();
    root?.replaceChildren();
  });
  return <article class="markdown-reader" ref={root} onClick={onClick} onPointerOver={onPointerOver} />;
}

/** `[ ]` / `[x]` markers from the parser become read-only checkboxes. */
function drawTasks(root: HTMLElement): void {
  for (const marker of root.querySelectorAll<HTMLElement>("span[data-task]")) {
    const box = document.createElement("input");
    box.type = "checkbox";
    box.disabled = true;
    box.checked = marker.dataset.task === "done";
    box.className = "markdown-task";
    marker.replaceWith(box);
  }
}

/**
 * Load each image as it nears the viewport, at most two at a time. Object URLs and
 * pending reads die with the document; a remote image keeps its alt text.
 */
function loadImages(app: AppContext, root: HTMLElement, target: FileTarget): () => void {
  const urls: string[] = [];
  const queue: HTMLImageElement[] = [];
  let running = 0;
  let live = true;

  const unavailable = (image: HTMLImageElement, reason: string) => {
    const label = document.createElement("span");
    label.className = "markdown-image-missing";
    label.textContent = image.alt || "image";
    label.title = reason;
    image.replaceWith(label);
  };
  const pump = () => {
    while (live && running < IMAGE_CONCURRENCY && queue.length) {
      const image = queue.shift()!;
      const reference = resolveReference(target.path, image.dataset.source ?? "", true);
      if (reference.kind !== "local") continue;
      running++;
      app.services.files
        .image({ scope: target.scope, path: reference.path })
        .then(
          (bytes) => {
            if (!live) return;
            const url = imageUrl(bytes, reference.path);
            urls.push(url);
            image.onerror = () => unavailable(image, `The browser cannot decode ${reference.path}.`);
            image.src = url;
          },
          (failure: unknown) => {
            if (live) unavailable(image, `${reference.path}: ${describeError(failure)}`);
          },
        )
        .finally(() => {
          running--;
          pump();
        });
    }
  };
  const observer = new IntersectionObserver(
    (entries) => {
      for (const entry of entries) {
        if (!entry.isIntersecting) continue;
        observer.unobserve(entry.target);
        queue.push(entry.target as HTMLImageElement);
      }
      pump();
    },
    { rootMargin: "600px 0px" },
  );

  for (const image of root.querySelectorAll<HTMLImageElement>("img[data-source]")) {
    const source = image.dataset.source ?? "";
    const reference = resolveReference(target.path, source, true);
    if (reference.kind === "data") image.src = reference.url;
    else if (reference.kind === "local" && isImage(reference.path)) {
      image.classList.add("markdown-image-pending");
      image.addEventListener("load", () => image.classList.remove("markdown-image-pending"), { once: true });
      observer.observe(image);
    } else if (reference.kind === "external") {
      // Web images load as the browser's own lazy images, without telling the host which page asked.
      image.loading = "lazy";
      image.referrerPolicy = "no-referrer";
      image.onerror = () => unavailable(image, `Could not load ${source}`);
      image.src = reference.url;
    } else unavailable(image, `Not an image in this checkout: ${source}`);
  }
  return () => {
    live = false;
    observer.disconnect();
    for (const url of urls) URL.revokeObjectURL(url);
  };
}

/** Color fenced blocks that name a language with the daemon's highlighter. */
function highlightCode(root: HTMLElement, highlight: CodeHighlighter): () => void {
  let live = true;
  for (const block of root.querySelectorAll<HTMLElement>("pre[data-lang] > code")) {
    const language = block.parentElement!.dataset.lang!;
    const code = block.textContent ?? "";
    void highlight(code.replace(/\n$/, ""), language).then(
      (colored) => {
        if (!live || !colored) return;
        const lines = colored.split(/\r?\n/).map((line) => parseLine(line, defaultTheme));
        // A highlighter that changed the text is ignored, as the source reader does.
        if (lines.map((runs) => runs.map((run) => run.text).join("")).join("\n") !== code.replace(/\n$/, "")) return;
        const fragment = document.createDocumentFragment();
        lines.forEach((runs, index) => {
          for (const run of runs) {
            const span = document.createElement("span");
            span.textContent = run.text;
            if (run.fg !== defaultTheme.fg) span.style.color = css(run.fg);
            if (run.bold) span.style.fontWeight = "bold";
            fragment.append(span);
          }
          if (index < lines.length - 1) fragment.append("\n");
        });
        block.replaceChildren(fragment);
      },
      () => {
        /* uncolored code is still readable */
      },
    );
  }
  return () => {
    live = false;
  };
}
