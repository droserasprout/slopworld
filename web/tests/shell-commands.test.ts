import { describe, expect, it } from "vitest";
import { zoomStep } from "../src/app/shellCommands";

describe("View: Zoom In / Zoom Out", () => {
  it("steps by 0.05, and an off-grid scale snaps to the grid first", () => {
    expect(zoomStep(1, 1)).toBe(1.05);
    expect(zoomStep(1, -1)).toBe(0.95);
    expect(zoomStep(1.12, 1)).toBe(1.15);
    expect(zoomStep(1.12, -1)).toBe(1.1);
    expect(zoomStep(1.1500000000000001, 1)).toBe(1.2);
  });

  it("walks the whole range without drift and stops at the limits", () => {
    const walk = (scale: number, direction: 1 | -1) =>
      Array.from({ length: 21 }, () => {
        scale = zoomStep(scale, direction);
        return scale;
      });
    const up = Array.from({ length: 20 }, (_, i) => (80 + i * 5) / 100);
    expect(walk(0.75, 1)).toEqual([...up, 1.75]);
    const down = Array.from({ length: 20 }, (_, i) => (170 - i * 5) / 100);
    expect(walk(1.75, -1)).toEqual([...down, 0.75]);
  });

  it("brings an out-of-range scale back to the nearest limit", () => {
    expect(zoomStep(3, 1)).toBe(1.75);
    expect(zoomStep(0.2, -1)).toBe(0.75);
  });
});
