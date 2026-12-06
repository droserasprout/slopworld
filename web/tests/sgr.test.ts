import { describe, expect, it } from "vitest";
import { rowGlyphs } from "../src/terminal/selection";
import { parseLine, xterm256 } from "../src/terminal/sgr";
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

/** Text a selection over columns `0..last` copies: each glyph once (`TerminalColumns.Slice`). */
function copied(line: string, last: number): string {
  const glyphs = rowGlyphs(line, last + 1);
  return glyphs
    .filter((glyph, index) => glyph && glyphs.indexOf(glyph) === index)
    .map((glyph) => glyph!.text)
    .join("");
}

const brightened = ([r, g, b]: readonly number[]) => [r, g, b].map((v) => Math.min(255, v! * 1.25));

// The browser draws emoji through font fallback, so there are no sprite atlas cases.
describe("parseLine, SGR cases", () => {
  it("keeps plain text default and gives no runs for an empty line", () => {
    expect(parse("hello").map((r) => [r.col, r.text, r.fg])).toEqual([[0, "hello", defaultTheme.fg]]);
    expect(parse("")).toEqual([]);
  });

  it("applies basic, bright, bright-background and grey colours", () => {
    expect(parse("\x1b[31mred")[0]!.fg).toEqual(defaultTheme.ansi[1]);
    expect(parse("\x1b[42mgreen")[0]!.bg).toEqual(defaultTheme.ansi[2]);
    expect(parse("\x1b[91mhi")[0]!.fg).toEqual(defaultTheme.ansi[9]);
    expect(parse("\x1b[100mbright background")[0]!.bg).toEqual(defaultTheme.ansi[8]);
    expect(parse("\x1b[38;5;196mhi")[0]!.fg).toEqual(xterm256(196, defaultTheme));
    expect(parse("\x1b[48;2;10;20;30mhi")[0]!.bg).toEqual([10, 20, 30]);
    expect(xterm256(232, defaultTheme)).toEqual([8, 8, 8]);
    expect(xterm256(255, defaultTheme)).toEqual([238, 238, 238]);
    expect(xterm256(-1, defaultTheme)).toEqual(defaultTheme.ansi[0]);
  });

  it("resets, merges same attributes and separates different ones", () => {
    expect(parse("\x1b[31mred\x1b[0mplain").map((r) => r.fg)).toEqual([defaultTheme.ansi[1], defaultTheme.fg]);
    expect(text("\x1b[31mhel\x1b[31mlo")).toEqual([[0, 5, "hello"]]);
    expect(parse("\x1b[31mred\x1b[32mgreen").map((r) => [r.text, r.fg])).toEqual([
      ["red", defaultTheme.ansi[1]],
      ["green", defaultTheme.ansi[2]],
    ]);
  });

  it("moves to the CHA column and keeps a supplementary glyph whole", () => {
    expect(text("\x1b[0mab\x1b[5Gc")).toEqual([
      [0, 2, "ab"],
      [4, 1, "c"],
    ]);
    expect(text("🤖\x1b[3G\x1b[31mX")).toEqual([
      [0, 2, "🤖"],
      [2, 1, "X"],
    ]);
  });

  it("brightens bold, including after a 256-colour value in the same escape", () => {
    const [bold] = parse("\x1b[1;31mhi");
    expect(bold!.bold).toBe(true);
    expect(bold!.fg).toEqual(brightened(defaultTheme.ansi[1]!));
    const [late] = parse("\x1b[38;5;196;1mhi");
    expect(late!.bold).toBe(true);
    expect(late!.fg).toEqual(brightened(xterm256(196, defaultTheme)));
  });

  it("dims faint text toward the background", () => {
    const [run] = parse("\x1b[2mhi");
    const { fg, bg } = defaultTheme;
    expect(run!.fg).toEqual(bg.map((from, i) => from + (fg[i]! - from) * 0.55));
  });

  it("clears individual attributes", () => {
    const [first, second] = parse("\x1b[1;2;7;31;42mA\x1b[22;27;39;49mB");
    expect([first!.bold, first!.bg, first!.fg]).toEqual([true, defaultTheme.ansi[1], defaultTheme.ansi[2]]);
    expect([second!.bold, second!.bg, second!.fg]).toEqual([false, null, defaultTheme.fg]);
  });

  it("keeps emoji sequences as one cluster with daemon cells and copies them once", () => {
    const pager = parse("\x1b[0m# \x1b[2;2z👋🏻\x1b[5G E1.0 waving hand");
    expect(pager.some((r) => r.text === "👋🏻" && r.cluster && r.cells === 2)).toBe(true);
    expect(pager.some((r) => r.text === " E1.0 waving hand" && !r.cluster)).toBe(true);
    for (const [wire, key] of [
      ["\x1b[0m# \x1b[4;2z❤️‍🔥\x1b[5G E13.1 heart on fire", "❤️‍🔥"],
      ["\x1b[0m# \x1b[2;2z❤️\x1b[5G E0.6 red heart", "❤️"],
    ] as const) {
      expect(
        parse(wire).some((r) => r.text === key && r.cluster),
        key,
      ).toBe(true);
    }
    // A marker shorter than the sequence clusters only what it counts; daemon columns rule
    // (`SgrTests.EmojiSequences` expected one cluster here, which its own parser never built).
    const short = parse("\x1b[0m# \x1b[3;1z❤️‍🔥\x1b[6G E13.1 heart on fire");
    expect(short.map((r) => [r.col, r.cells, r.text, r.cluster]).slice(1, 3)).toEqual([
      [2, 1, "❤️‍", true],
      [3, 2, "🔥", false],
    ]);
    expect(copied("\x1b[0m# \x1b[3;1z❤️‍🔥\x1b[6G E13.1 heart on fire", 4)).toBe("# ❤️‍🔥");
    const cases: readonly [string, string, number][] = [
      ["\x1b[0m\x1b[2;2z✍🏻\x1b[3Gx", "✍🏻", 2],
      ["\x1b[0m\x1b[3;1z1️⃣x", "1️⃣", 1],
      [
        "\x1b[0m\x1b[7;2z🏴\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}x",
        "🏴\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}",
        2,
      ],
    ];
    for (const [wire, key, width] of cases) {
      const [run] = parse(wire);
      expect([run!.text, run!.cells, run!.cluster], key).toEqual([key, width, true]);
      expect(copied(wire, width), key).toBe(key + "x");
    }
    const combining = parse("\x1b[0m\x1b[2;1ze\u0301x");
    expect(combining[0]!.text).toBe("e\u0301");
    expect(copied("\x1b[0m\x1b[2;1ze\u0301x", 1)).toBe("e\u0301x");
  });

  it("copies split emoji sequences as the daemon wrote them", () => {
    // Joined across CHA hops, these are several runs; the copy still keeps every scalar once.
    for (const [wire, key, width] of [
      ["\x1b[0m\x1b[2;2z👩‍\x1b[3G💻\x1b[5Gx", "👩‍💻", 4],
      ["\x1b[0m👍\x1b[3G🏽\x1b[5Gx", "👍🏽", 4],
      ["\x1b[0m🇺\x1b[3G🇾\x1b[5Gx", "🇺🇾", 4],
      ["\x1b[0m👩\x1b[3G\x1b[2;2z🏽‍\x1b[5G💻\x1b[7Gx", "👩🏽‍💻", 6],
      ["\x1b[0m\x1b[3;2z🏳️‍\x1b[3G🌈\x1b[5Gx", "🏳️‍🌈", 4],
    ] as const) {
      expect(copied(wire, width), key).toBe(key + "x");
    }
  });

  it("keeps long combining clusters in one cell and leaves impossible counts as text", () => {
    for (const marks of [32, 128]) {
      const cluster = "e" + "\u0301".repeat(marks);
      const wire = `\x1b[0m\x1b[${marks + 1};1z${cluster}x`;
      const runs = parse(wire);
      expect(runs.map((r) => [r.col, r.cells, r.cluster])).toEqual([
        [0, 1, true],
        [1, 1, false],
      ]);
      expect(copied(wire, 1)).toBe(cluster + "x");
    }
    expect(parse("\x1b[2147483647;1zex")[0]!.text).toBe("ex");
  });

  it("does not consume an incomplete cluster payload", () => {
    for (const wire of ["\x1b[3;1z😀x", "\x1b[3;1ze\x1b[0mx"]) {
      const runs = parse(wire);
      const last = runs[runs.length - 1]!;
      expect(runs[0]!.cluster).toBe(false);
      expect(last.col + last.cells).toBe(2);
    }
  });
});
