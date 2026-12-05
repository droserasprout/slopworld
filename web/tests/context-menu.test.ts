import { describe, expect, it } from "vitest";
import { nativeContextMenuAllowed } from "../src/platform/contextMenu";

const inside = (...matching: string[]) => ({
  closest: (selector: string) => (selector.split(", ").some((s) => matching.includes(s)) ? {} : null),
});

describe("native context menu", () => {
  it("is cancelled where SlopWorld has no menu of its own", () => {
    expect(nativeContextMenuAllowed(inside())).toBe(false);
    expect(nativeContextMenuAllowed(null)).toBe(false);
  });

  it("stays for text fields and links", () => {
    for (const selector of ["input", "textarea", "[contenteditable='true']", "a[href]"]) {
      expect(nativeContextMenuAllowed(inside(selector))).toBe(true);
    }
  });
});
