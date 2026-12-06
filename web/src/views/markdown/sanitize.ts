//! Markdown HTML policy: DOMPurify's display subset, and only HTML `a href` and `img src`
//! keep an address, so the browser never fetches or navigates for a document.

import DOMPurify from "dompurify";

const XHTML = "http://www.w3.org/1999/xhtml";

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
  // Settle addresses while the document is inert, before the browser fetches anything.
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

export function sanitizeMarkdown(html: string): DocumentFragment | string {
  return purify().sanitize(html, PURIFY_CONFIG) ?? "";
}
