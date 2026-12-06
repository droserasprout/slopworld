import { describe, expect, it } from "vitest";
import { zoomStep } from "../src/app/shellCommands";

describe("View: Zoom In / Zoom Out", () => {
  it("snaps to the quarter grid first, then steps, within the web's range", () => {
    expect(zoomStep(1, 1)).toBe(1.25);
    expect(zoomStep(1.1, 1)).toBe(1.25);
    expect(zoomStep(1.1, -1)).toBe(1);
    expect(zoomStep(1.3, -1)).toBe(1.25);
    expect(zoomStep(1.75, 1)).toBe(1.75);
    expect(zoomStep(0.75, -1)).toBe(0.75);
  });
});
