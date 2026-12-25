import { describe, expect, it } from "vitest";
import { headingSlug, renderMarkdown, resolveReference } from "../src/views/markdown/markdown";
import { attributeFate } from "../src/views/markdown/sanitize";

describe("Markdown rendering", () => {
  it("keeps fenced code whitespace and names the language in a data attribute", () => {
    expect(renderMarkdown("```ts\n  const value = 1;\n```")).toBe(
      '<pre data-lang="ts"><code>  const value = 1;\n</code></pre>\n',
    );
  });

  it("keeps a prompt's tags and line breaks visible", () => {
    const html = renderMarkdown("<task>\nfirst\nsecond\n</task>\n\n- [x] done", true);
    expect(html).toContain("&lt;task&gt;<br>\nfirst<br>\nsecond<br>\n&lt;/task&gt;");
    expect(html).toContain('<span data-task="done"></span>');
    expect(renderMarkdown("first\nsecond")).toBe("<p>first\nsecond</p>\n");
  });

  it("renders nested lists, tables with alignment, and strikethrough", () => {
    const html = renderMarkdown("- a\n  - b\n\n| x | y |\n|:-|-:|\n| 1 | 2 |\n\n~~gone~~");
    expect(html).toContain("<ul>\n<li>a\n<ul>\n<li>b</li>");
    expect(html).toContain('<th align="left">x</th>');
    expect(html).toContain('<td align="right">2</td>');
    expect(html).not.toContain("style=");
    expect(html).toContain("<s>gone</s>");
  });

  it("turns task markers into data markers the preview draws", () => {
    const html = renderMarkdown("- [ ] open\n- [x] done\n- [y] plain");
    expect(html).toContain('<li data-task-item=""><span data-task="open"></span>open</li>');
    expect(html).toContain('<span data-task="done"></span>done');
    expect(html).toContain("<li>[y] plain</li>");
  });

  it("gives headings GitHub ids, numbering repeats", () => {
    const html = renderMarkdown("# Getting Started!\n\n## Getting Started");
    expect(html).toContain('<h1 id="getting-started">');
    expect(html).toContain('<h2 id="getting-started-1">');
    expect(headingSlug("Résumé & API v2")).toBe("résumé--api-v2");
  });

  it("passes raw HTML on for the sanitizer", () => {
    expect(renderMarkdown("<details><summary>More</summary>\n\nBody\n</details>")).toContain(
      "<details><summary>More</summary>",
    );
  });
});

describe("Markdown references", () => {
  it("resolves checkout files relative to the document, root-relative with a leading slash", () => {
    expect(resolveReference("docs/guide/a.md", "../b.md")).toEqual({ kind: "local", path: "docs/b.md" });
    expect(resolveReference("docs/a.md", "/src/main.rs#L12")).toEqual({ kind: "local", path: "src/main.rs", line: 12 });
    expect(resolveReference("docs/a.md", "img%20one.png?raw=1", true)).toEqual({
      kind: "local",
      path: "docs/img one.png",
    });
  });

  it("refuses paths that climb out of the checkout", () => {
    expect(resolveReference("a.md", "../../etc/passwd")).toEqual({ kind: "none" });
  });

  it("opens web and mail links outside and scrolls anchors, but loads images only from the checkout", () => {
    expect(resolveReference("a.md", "https://example.com")).toEqual({ kind: "external", url: "https://example.com" });
    expect(resolveReference("a.md", "mailto:a@b.c")).toEqual({ kind: "external", url: "mailto:a@b.c" });
    expect(resolveReference("a.md", "#install")).toEqual({ kind: "anchor", id: "install" });
    expect(resolveReference("a.md", "javascript:alert(1)")).toEqual({ kind: "none" });
    for (const source of [
      "https://example.com/x.png",
      "http://127.0.0.1:7717/api/highlight/themes?command=/p/bat",
      "//example.com/x.png",
      "mailto:a@b.c",
      "data:image/png;base64,AAAA",
    ])
      expect(resolveReference("a.md", source, true)).toEqual({ kind: "none" });
    expect(resolveReference("docs/a.md", "/api/x.png", true)).toEqual({ kind: "local", path: "api/x.png" });
  });
});

describe("Markdown address policy", () => {
  const HTML = "http://www.w3.org/1999/xhtml";
  const SVG = "http://www.w3.org/2000/svg";

  it("keeps addresses only on HTML links, and moves HTML image sources aside", () => {
    expect(attributeFate(HTML, "a", "href", "https://example.com")).toBe("keep");
    expect(attributeFate(HTML, "img", "src", "x.png")).toBe("defer");
    expect(attributeFate(HTML, "img", "alt", "badge")).toBe("keep");
    expect(attributeFate(HTML, "th", "align", "left")).toBe("keep");
  });

  it("drops SVG links, SVG resources, image maps and every other address", () => {
    expect(attributeFate(SVG, "a", "xlink:href", "https://evil.example")).toBe("drop");
    expect(attributeFate(SVG, "a", "href", "https://evil.example")).toBe("drop");
    expect(attributeFate(SVG, "image", "href", "/api/highlight/themes")).toBe("drop");
    expect(attributeFate(SVG, "feImage", "xlink:href", "https://t.example/p.gif")).toBe("drop");
    expect(attributeFate(HTML, "area", "href", "https://evil.example")).toBe("drop");
    expect(attributeFate(HTML, "img", "usemap", "#m")).toBe("drop");
    expect(attributeFate(HTML, "blockquote", "cite", "https://t.example")).toBe("drop");
    expect(attributeFate(HTML, "a", "ping", "https://t.example")).toBe("drop");
    expect(attributeFate(HTML, "img", "srcset", "x.png 2x")).toBe("drop");
  });

  it("drops url() references outside the document but keeps fragment ones", () => {
    expect(attributeFate(SVG, "rect", "fill", "url(https://t.example/p.svg#a)")).toBe("drop");
    expect(attributeFate(SVG, "rect", "filter", "url( '/api/x.svg#f' )")).toBe("drop");
    expect(attributeFate(SVG, "rect", "fill", "url(#gradient)")).toBe("keep");
    expect(attributeFate(SVG, "rect", "fill", "red")).toBe("keep");
  });

  it("keeps text that only mentions url(), as alt text, titles and labels never load it", () => {
    expect(attributeFate(HTML, "img", "alt", "see url(https://t.example)")).toBe("keep");
    expect(attributeFate(HTML, "abbr", "title", "url(x)")).toBe("keep");
    expect(attributeFate(SVG, "svg", "aria-label", "url(x)")).toBe("keep");
  });
});
