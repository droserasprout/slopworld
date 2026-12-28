import { describe, expect, it } from "vitest";
import { keepsBrowserDefault } from "../src/platform/contextMenu";

const inside = (...matching: string[]) => ({
  closest: (selector: string) => (selector.split(", ").some((s) => matching.includes(s)) ? {} : null),
});

describe("browser default on right-click and middle-click", () => {
  it("is cancelled where SlopWorld has no menu of its own", () => {
    expect(keepsBrowserDefault(inside())).toBe(false);
    expect(keepsBrowserDefault(null)).toBe(false);
  });

  it("stays for text fields and links", () => {
    for (const selector of ["input", "textarea", "[contenteditable='true']", "a[href]"]) {
      expect(keepsBrowserDefault(inside(selector))).toBe(true);
    }
  });
});
