//! The Markdown preview's HTML policy. DOMPurify keeps the display subset (no scripts,
//! forms, styles or page classes), and a URL policy on top lets exactly two attributes
//! carry an address: `href` on an HTML `a`, which `MarkdownPreview` intercepts on click,
//! and `src` on an HTML `img`, which moves aside so the preview decides what loads.
//! Every other address-bearing attribute goes, on every element in every namespace:
//! SVG `<a xlink:href>`, `<image href>`, `<feImage href>`, `<area href>`, `usemap`, and
//! presentation attributes such as `fill="url(https://…)"`. The browser therefore never
//! fetches or navigates on a document's behalf.

import DOMPurify from "dompurify";

const XHTML = "http://www.w3.org/1999/xhtml";

/** Attributes whose value is an address a browser may fetch or navigate to. */
const URL_ATTRIBUTES = new Set([
  "action",
  "archive",
  "background",
  "cite",
  "classid",
  "codebase",
  "data",
  "dynsrc",
  "formaction",
  "href",
  "icon",
  "longdesc",
  "lowsrc",
  "manifest",
  "ping",
  "poster",
  "profile",
  "src",
  "srcset",
  "usemap",
  "base",
]);

/** A `url(...)` reference to anything but a fragment in this document. */
const EXTERNAL_URL_REFERENCE = /url\s*\(\s*['"]?\s*(?!#)/i;

/** What the preview's policy does with one attribute. `defer` moves an image source aside. */
export type AttributeFate = "keep" | "drop" | "defer";

export function attributeFate(namespace: string | null, tag: string, name: string, value: string): AttributeFate {
  const lower = name.toLowerCase();
  // `xlink:href` and `xml:base` are addresses whatever their prefix.
  const local = lower.slice(lower.lastIndexOf(":") + 1);
  if (URL_ATTRIBUTES.has(local)) {
    const html = namespace === XHTML;
    const element = tag.toLowerCase();
    if (html && element === "a" && lower === "href") return "keep";
    if (html && element === "img" && lower === "src") return "defer";
    return "drop";
  }
  // Text the browser only shows or reads aloud never loads a `url(...)` it mentions.
  if (local === "alt" || local === "title" || local.startsWith("aria-")) return "keep";
  return EXTERNAL_URL_REFERENCE.test(value) ? "drop" : "keep";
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
    // Image maps and SVG images link or load past the policy; their attributes would go anyway.
    "map",
    "area",
    "image",
    "feimage",
  ],
  FORBID_ATTR: ["style", "class", "srcset", "background", "poster", "action", "formaction", "usemap"],
};

let purifier: ReturnType<typeof DOMPurify> | undefined;
function purify(): ReturnType<typeof DOMPurify> {
  if (purifier) return purifier;
  purifier = DOMPurify(window);
  // Addresses are settled while the document is still inert, so the browser fetches
  // nothing before the preview has decided what each image may load.
  purifier.addHook("afterSanitizeAttributes", (node) => {
    for (const attribute of Array.from(node.attributes ?? [])) {
      const fate = attributeFate(node.namespaceURI, node.localName, attribute.name, attribute.value);
      if (fate === "keep") continue;
      node.removeAttributeNode(attribute);
      if (fate === "defer" && attribute.value) node.setAttribute("data-source", attribute.value);
    }
  });
  return purifier;
}

/** Rendered Markdown HTML as an inert fragment the preview may attach. */
export function sanitizeMarkdown(html: string): DocumentFragment | string {
  return purify().sanitize(html, PURIFY_CONFIG) ?? "";
}
