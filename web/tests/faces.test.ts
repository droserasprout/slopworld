import { describe, expect, it } from "vitest";
import { FACE_GRID, type Face, type FaceTone, faceFor, faceSeed, hatOf } from "../src/ui/faces/face";

const TONES: readonly FaceTone[] = ["fill", "shade", "ink", "hat", "brim"];

/** Rasterize a face's run paths back into a grid of tones. */
function cells(face: Face): (FaceTone | null)[][] {
  const grid: (FaceTone | null)[][] = Array.from({ length: FACE_GRID }, () =>
    Array<FaceTone | null>(FACE_GRID).fill(null),
  );
  for (const tone of TONES) {
    for (const run of face.paths[tone].matchAll(/M(\d+) (\d+)h(\d+)v1h-(\d+)z/g)) {
      const [x, y, width, back] = run.slice(1).map(Number) as [number, number, number, number];
      expect(back).toBe(width);
      for (let col = x; col < x + width; col++) {
        expect(col).toBeLessThan(FACE_GRID);
        expect(grid[y]![col], `cell ${y},${col} drawn twice`).toBeNull();
        grid[y]![col] = tone;
      }
    }
    // Nothing but whole runs: a malformed path would leave text the regex skipped.
    expect(face.paths[tone].replace(/M\d+ \d+h\d+v1h-\d+z/g, "")).toBe("");
  }
  return grid;
}

const seeds = Array.from({ length: 200 }, (_, i) => `${(i * 2654435761) >>> 0}`.padStart(16, "0"));

describe("agent faces", () => {
  it("draws the same face for the same seed", () => {
    for (const seed of seeds.slice(0, 20)) expect(faceFor(seed)).toEqual(faceFor(`${seed}`.slice(0)));
  });

  it("keeps every face inside the grid, mirrored and with features", () => {
    for (const seed of seeds) {
      const grid = cells(faceFor(seed));
      expect(grid.length).toBe(FACE_GRID);
      for (const row of grid) expect(row).toEqual([...row].reverse());
      expect(grid.flat()).toContain("ink");
      expect(faceFor(seed).hue).toBeGreaterThanOrEqual(0);
      expect(faceFor(seed).hue).toBeLessThan(360);
    }
  });

  it("puts a hard hat over the same face, clear of its features", () => {
    for (const seed of seeds) {
      const [bare, hatted] = [cells(faceFor(seed)), cells(faceFor(seed, true))];
      expect(faceFor(seed, true).hue).toBe(faceFor(seed).hue);
      expect(hatted.slice(4)).toEqual(bare.slice(4));
      expect(new Set(hatted.slice(0, 4).flat())).toEqual(new Set([null, "hat", "brim"]));
      expect(bare.flat()).not.toContain("hat");
    }
  });

  it("colors a worker's hat by its parent, grey for a flow's or a gone one", () => {
    const lead = { name: "lead", id: "1111111111111111", worker: undefined };
    const worker = (parent: string) => ({ name: "w", id: "2", worker: { enabled: true, parent } });
    expect(hatOf([lead], worker("lead"))).toBe(faceFor(lead.id).hue);
    expect(hatOf([lead], worker("flow:deliver#r-12"))).toBe("grey");
    expect(hatOf([lead], worker("gone"))).toBe("grey");
    expect(hatOf([lead], lead)).toBeUndefined();
  });

  it("tells agents apart", () => {
    const distinct = new Set(seeds.map((seed) => JSON.stringify(faceFor(seed))));
    expect(distinct.size).toBe(seeds.length);
    const hues = new Set(seeds.map((seed) => Math.floor(faceFor(seed).hue / 30)));
    expect(hues.size).toBe(12);
  });

  it("follows the stable ID through a rename and falls back to the name", () => {
    const before = [{ name: "alpha", id: "1111111111111111" }];
    const after = [{ name: "beta", id: "1111111111111111" }];
    expect(faceSeed(before, "alpha")).toBe(faceSeed(after, "beta"));
    // A gone session, or a daemon that sends no ID, keys on the name.
    expect(faceSeed(after, "alpha")).toBe("alpha");
    expect(faceSeed([{ name: "gamma", id: "" }], "gamma")).toBe("gamma");
  });
});
