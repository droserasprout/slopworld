import { describe, expect, it } from "vitest";
import { shellHeight } from "../src/platform/viewport";

describe("shell height", () => {
  it("follows the visible height when the soft keyboard covers the page", () => {
    expect(shellHeight({ height: 412.4, scale: 1 }, 800)).toBe(412);
    expect(shellHeight({ height: 800, scale: 1 }, 800)).toBe(800);
  });

  it("keeps the full height while pinch-zoomed", () => {
    expect(shellHeight({ height: 400, scale: 2 }, 800)).toBe(800);
  });
});
