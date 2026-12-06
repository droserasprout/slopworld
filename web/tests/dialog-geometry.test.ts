import { describe, expect, it } from "vitest";
import { moveRect, resizeRect } from "../src/ui/kit/dialogGeometry";

const viewport = { width: 1000, height: 800 };
const start = { x: 100, y: 100, width: 400, height: 300 };

describe("dialog geometry", () => {
  it("moves by the pointer delta", () => {
    expect(moveRect(start, 50, -20, viewport, 40)).toEqual({ ...start, x: 150, y: 80 });
  });

  it("keeps the title reachable when dragged off screen", () => {
    const moved = moveRect(start, -2000, -2000, viewport, 40);
    expect(moved.y).toBe(0);
    expect(moved.x + moved.width).toBeGreaterThanOrEqual(48);
    const below = moveRect(start, 3000, 3000, viewport, 40);
    expect(below.x).toBeLessThanOrEqual(viewport.width - 48);
    expect(below.y).toBe(viewport.height - 40);
  });

  it("resizes from the corner without going below the minimum", () => {
    expect(resizeRect(start, 100, 50, { width: 150, height: 150 }, viewport)).toEqual({
      ...start,
      width: 500,
      height: 350,
    });
    expect(resizeRect(start, -1000, -1000, { width: 400, height: 300 }, viewport)).toEqual(start);
  });

  it("stops the corner at the viewport edge", () => {
    const grown = resizeRect(start, 5000, 5000, { width: 150, height: 150 }, viewport);
    expect(grown.width).toBe(900);
    expect(grown.height).toBe(700);
  });

  it("caps a minimum larger than the viewport at the viewport", () => {
    const small = { width: 300, height: 200 };
    const shrunk = resizeRect({ x: 0, y: 0, width: 300, height: 200 }, -100, -100, { width: 600, height: 800 }, small);
    expect(shrunk).toEqual({ x: 0, y: 0, width: 300, height: 200 });
  });
});
