import { describe, expect, it } from "vitest";
import { imageUrl } from "../src/views/readers/ReaderImage";

const text = (value: string) => new TextEncoder().encode(value);

describe("reader image URLs", () => {
  it("gives SVG bytes an opaque-origin data: URL, never a same-origin blob: URL", () => {
    // A blob: URL carries the app's origin, so an SVG opened from it as a top-level
    // document (dragged to the tab bar) would run its script with the app's credentials.
    const svg = '<svg xmlns="http://www.w3.org/2000/svg"><script>alert("é")</script></svg>';
    const url = imageUrl(text(svg), "notes/arch.SVG");
    expect(url.startsWith("data:image/svg+xml;base64,")).toBe(true);
    const decoded = Uint8Array.from(atob(url.slice(url.indexOf(",") + 1)), (char) => char.charCodeAt(0));
    expect(new TextDecoder().decode(decoded)).toBe(svg);
  });

  it("encodes large SVGs whole", () => {
    const svg = `<svg xmlns="http://www.w3.org/2000/svg"><!--${"x".repeat(300_000)}--></svg>`;
    const url = imageUrl(text(svg), "big.svg");
    expect(atob(url.slice(url.indexOf(",") + 1))).toBe(svg);
  });

  it("keeps sniffed raster images as blob: URLs, even when named .svg", () => {
    const png = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
    expect(imageUrl(png, "a.png").startsWith("blob:")).toBe(true);
    expect(imageUrl(png, "a.svg").startsWith("blob:")).toBe(true);
  });
});
