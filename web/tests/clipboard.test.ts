import { describe, expect, it } from "vitest";
import { middleClickDefaultAllowed } from "../src/platform/clipboard";

const inside = (...matching: string[]) => ({
  closest: (selector: string) => (selector.split(", ").some((s) => matching.includes(s)) ? {} : null),
});

describe("middle-click guard", () => {
  it("cancels the browser's middle-click paste outside fields and links", () => {
    // A sidebar row: Firefox would paste PRIMARY into the focused terminal input.
    expect(middleClickDefaultAllowed(inside())).toBe(false);
    expect(middleClickDefaultAllowed(null)).toBe(false);
  });

  it("leaves fields and links their own middle-click", () => {
    expect(middleClickDefaultAllowed(inside("input"))).toBe(true);
    expect(middleClickDefaultAllowed(inside("textarea"))).toBe(true);
    expect(middleClickDefaultAllowed(inside("[contenteditable='true']"))).toBe(true);
    expect(middleClickDefaultAllowed(inside("a[href]"))).toBe(true);
  });
});
