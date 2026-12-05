import { describe, expect, it } from "vitest";
import { headingSlug, renderMarkdown, resolveReference } from "../src/views/markdown/markdown";

describe("Markdown rendering", () => {
  it("keeps fenced code whitespace and names the language in a data attribute", () => {
    expect(renderMarkdown("```ts\n  const value = 1;\n```")).toBe(
      '<pre data-lang="ts"><code>  const value = 1;\n</code></pre>\n',
    );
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

  it("opens web and mail links outside, scrolls anchors, and loads web images", () => {
    expect(resolveReference("a.md", "https://example.com")).toEqual({ kind: "external", url: "https://example.com" });
    expect(resolveReference("a.md", "mailto:a@b.c")).toEqual({ kind: "external", url: "mailto:a@b.c" });
    expect(resolveReference("a.md", "#install")).toEqual({ kind: "anchor", id: "install" });
    expect(resolveReference("a.md", "https://example.com/x.png", true)).toEqual({
      kind: "external",
      url: "https://example.com/x.png",
    });
    expect(resolveReference("a.md", "mailto:a@b.c", true)).toEqual({ kind: "none" });
    expect(resolveReference("a.md", "javascript:alert(1)")).toEqual({ kind: "none" });
    expect(resolveReference("a.md", "data:image/png;base64,AAAA", true)).toEqual({
      kind: "data",
      url: "data:image/png;base64,AAAA",
    });
  });
});
