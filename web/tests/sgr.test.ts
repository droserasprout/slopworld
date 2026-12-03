import { describe, expect, it } from "vitest";
import { parseLine } from "../src/terminal/sgr";
import { defaultTheme } from "../src/terminal/theme";

const parse = (line: string) => parseLine(line, defaultTheme);
const text = (line: string) => parse(line).map((r) => [r.col, r.cells, r.text]);

describe("parseLine", () => {
  it("merges runs that draw identically", () => {
    expect(text("\x1b[0mab\x1b[0mcd")).toEqual([[0, 4, "abcd"]]);
  });

  it("splits on colour changes and applies ANSI, 256 and truecolour", () => {
    const runs = parse("\x1b[31ma\x1b[38;5;21mb\x1b[38;2;1;2;3mc");
    expect(runs.map((r) => r.fg)).toEqual([defaultTheme.ansi[1], [0, 0, 255], [1, 2, 3]]);
  });

  it("marks a glyph wide when CHA skips one column after it", () => {
    // "a界" then CHA to column 4 (1-based) => 界 occupies cells 1-2.
    expect(text("a界\x1b[4Gb")).toEqual([
      [0, 1, "a"],
      [1, 2, "界"],
      [3, 1, "b"],
    ]);
  });

  it("decodes private cluster markers atomically", () => {
    const family = "👨‍👩‍👧";
    const runs = parse(`x\x1b[5;2z${family}y`);
    expect(runs.map((r) => [r.col, r.cells, r.text, r.cluster])).toEqual([
      [0, 1, "x", false],
      [1, 2, family, true],
      [3, 1, "y", false],
    ]);
  });

  it("ignores malformed cluster markers without moving the pen", () => {
    expect(text("\x1b[9;2zab")).toEqual([[0, 2, "ab"]]);
  });

  it("keeps OSC 8 links across SGR resets and ends them on an empty URI", () => {
    const runs = parse("\x1b]8;;https://x.test\x07\x1b[0mlink\x1b]8;;\x07 after");
    expect(runs.map((r) => [r.text, r.url])).toEqual([
      ["link", "https://x.test"],
      [" after", null],
    ]);
  });

  it("reverse video swaps the pair against defaults", () => {
    const [run] = parse("\x1b[7mx");
    expect(run!.fg).toEqual(defaultTheme.bg);
    expect(run!.bg).toEqual(defaultTheme.fg);
  });
});
