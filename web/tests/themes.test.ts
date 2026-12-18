import { describe, expect, it } from "vitest";
import { defaultTheme } from "../src/terminal/theme";
import builtins from "../src/ui/themes/builtins.json";
import {
  activeSlot,
  bounded,
  DEFAULT_THEMES,
  palettes,
  parseTheme,
  sidebarWidth,
  slotKey,
  slotPalettes,
  terminalPalette,
  uiPalette,
} from "../src/ui/themes/themes";

const ui = (id: string, extra = "") =>
  `version = 1\nid = "${id}"\nlabel = "${id}"\naccent = "#112233"\nviewBg = "#000000"\nlead = "#ffffff"\n${extra}`;
const ansi = Array.from({ length: 16 }, (_, i) => `"#0000${i.toString(16).padStart(2, "0")}"`);
const terminal = (id: string, colors = ansi) => `version = 1
id = "${id}"
label = "${id}"
fg = "#010203"
bg = "#040506"
cursor = "#070809"
cursorText = "#0a0b0c"
ansi = [
${colors.map((color) => `  ${color},  # a color`).join("\n")}
]
`;

describe("theme files", () => {
  it("maps UI colors to shell tokens", () => {
    expect(parseTheme(ui("mine", 'bad = "#ff0000"\r\n'))).toEqual({
      id: "mine",
      label: "mine",
      ui: { "--accent": "#112233", "--bg": "#000000", "--fg": "#ffffff", "--danger": "#ff0000" },
    });
  });

  it("reads a terminal's colors from a commented multi-line array", () => {
    const theme = parseTheme(terminal("mine")).terminal!;
    expect(theme.fg).toEqual([1, 2, 3]);
    expect(theme.ansi).toHaveLength(16);
    expect(theme.ansi[15]).toEqual([0, 0, 15]);
  });

  it("keeps # inside either string delimiter and drops comments", () => {
    const text = ui("mine").replace('label = "mine"', "# a comment\nlabel = 'Theme #1' # trailing");
    expect(parseTheme(text).label).toBe("Theme #1");
  });

  it.each([
    ["a duplicate field", ui("mine", 'id = "again"')],
    ["a line that is not a field", ui("mine", "nonsense")],
    ["an unclosed array", `${ui("mine")}ansi = [\n"#000000",`],
    ["an invalid UI color", ui("mine", 'bad = "red"')],
    ["a missing UI color", ui("mine").replace(/lead.*/, "")],
    ["fifteen ANSI colors", terminal("mine", ansi.slice(1))],
    ["another version", ui("mine").replace("version = 1", "version = 2")],
    ["a reserved ID", ui("match-ui")],
    ["an ID with a path", ui("../mine")],
    ["a blank label", ui("mine").replace('label = "mine"', 'label = " "')],
    ["an appearance other than dark or light", ui("mine", 'appearance = "dim"')],
  ])("refuses %s", (_name, text) => {
    expect(() => parseTheme(text)).toThrow();
  });
});

describe("theme choice", () => {
  it("adds user themes of the asked kind, skips broken ones, and leads with SlopWorld's", () => {
    const shared = { uiThemes: { a: ui("aaa"), b: "broken", c: 5, d: terminal("not-ui") } };
    const ids = palettes(shared, "ui").map(({ id }) => id);
    expect(ids).toContain("aaa");
    expect(ids).not.toContain("not-ui");
    const own = ids.filter((id) => id.startsWith("slopworld-"));
    expect(own.length).toBeGreaterThan(0);
    expect(ids.slice(0, own.length)).toEqual(own);
  });

  it("lists each slot's own themes, untagged ones, and the slot's current choice", () => {
    const shared = { uiThemes: { a: ui("lit", 'appearance = "light"'), b: ui("any") } };
    const ids = (layer: Record<string, unknown>, slot: "dark" | "light") =>
      slotPalettes(layer, slot).map(({ id }) => id);
    expect(ids(shared, "dark")).toEqual(expect.arrayContaining([DEFAULT_THEMES.dark, "any"]));
    expect(ids(shared, "dark")).not.toContain("lit");
    expect(ids(shared, "dark")).not.toContain(DEFAULT_THEMES.light);
    expect(ids(shared, "light")).toEqual(expect.arrayContaining([DEFAULT_THEMES.light, "lit", "any"]));
    expect(ids(shared, "light")).not.toContain(DEFAULT_THEMES.dark);
    expect(ids({ ...shared, [slotKey("dark")]: "lit" }, "dark")).toContain("lit");
  });

  it("lets a user theme replace a built-in one with its ID", () => {
    const found = palettes({ uiThemes: { x: ui(DEFAULT_THEMES.dark) } }, "ui").filter(
      ({ id }) => id === DEFAULT_THEMES.dark,
    );
    expect(found.map(({ ui }) => ui!["--accent"])).toEqual(["#112233"]);
  });

  it("falls back to the slot's default when its theme is missing", () => {
    expect(uiPalette({ [slotKey("light")]: "deleted" }, "light")?.id).toBe(DEFAULT_THEMES.light);
    expect(uiPalette({ uiThemes: { x: ui("mine") }, [slotKey("dark")]: "mine" }, "dark")?.id).toBe("mine");
  });

  it("colors the terminal by its own theme, else the UI theme's, else the default", () => {
    const shared = { terminalThemes: { x: terminal("mine") } };
    const fg = (extra: object) => terminalPalette({ ...shared, ...extra }, "dark").theme.fg;
    expect(fg({ terminalTheme: "mine" })).toEqual([1, 2, 3]);
    expect(fg({ uiThemeDark: "mine" })).toEqual([1, 2, 3]);
    expect(fg({ terminalTheme: "deleted", uiThemeDark: "mine" })).toEqual([1, 2, 3]);
    expect(fg({ uiThemeDark: "deleted" })).toEqual(fg({}));
  });

  it("overrides only the cursor, and only with a color", () => {
    const theme = (color: unknown) => terminalPalette({ terminalCursorColor: color }, "dark").theme;
    expect(theme("#010203")).toEqual({ ...theme(undefined), cursor: [1, 2, 3] });
    expect(theme("red")).toEqual(theme(undefined));
    expect(theme(undefined).ansi).toHaveLength(defaultTheme.ansi.length);
  });

  it("keeps the terminal theme object across preference writes that do not touch it", () => {
    // Each write republishes fresh layer objects; the accepted copy is parsed from JSON.
    const layer = () => ({
      terminalThemes: { x: terminal("mine") },
      terminalTheme: "mine",
      terminalCursorColor: "#010203",
    });
    const first = terminalPalette(layer(), "dark").theme;
    expect(terminalPalette({ ...layer(), sidebarFold: true }, "dark").theme).toBe(first);
    expect(palettes(layer(), "terminal")).toBe(palettes(JSON.parse(JSON.stringify(layer())), "terminal"));
    expect(terminalPalette({ ...layer(), terminalCursorColor: "#030201" }, "dark").theme).not.toBe(first);
    const edited = { ...layer(), terminalThemes: { x: terminal("mine", [...ansi].reverse()) } };
    expect(terminalPalette(edited, "dark").theme.ansi[0]).toEqual([0, 0, 15]);
  });

  it("follows the OS only in system mode", () => {
    expect(activeSlot({}, true)).toBe("light");
    expect(activeSlot({}, false)).toBe("dark");
    expect(activeSlot({ colorMode: "light" }, false)).toBe("light");
    expect(activeSlot({ colorMode: "system" }, true)).toBe("light");
    expect(activeSlot({ colorMode: "system" }, false)).toBe("dark");
  });

  it("clamps numbers and replaces what is not one", () => {
    expect([bounded(9, 0, 5, 1), bounded(-9, 0, 5, 1), bounded(NaN, 0, 5, 1), bounded("3", 0, 5, 1)]).toEqual([
      5, 0, 1, 1,
    ]);
    expect([sidebarWidth(1), sidebarWidth(9999), sidebarWidth(200.6), sidebarWidth(undefined)]).toEqual([
      150, 460, 201, 270,
    ]);
  });
});

/** WCAG 2 contrast of two colours, the first composited over `under` when it has alpha. */
function contrast(color: string, under: string): number {
  const channels = (hex: string) => [1, 3, 5, 7].map((at) => Number.parseInt(hex.slice(at, at + 2) || "ff", 16) / 255);
  const [r, g, b, a] = channels(color) as [number, number, number, number];
  const [R, G, B] = channels(under) as [number, number, number];
  const mixed = [r * a + R * (1 - a), g * a + G * (1 - a), b * a + B * (1 - a)];
  const luminance = (c: readonly number[]) =>
    c
      .map((x) => (x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4))
      .reduce((sum, x, i) => sum + x * [0.2126, 0.7152, 0.0722][i]!, 0);
  const [hi, lo] = [luminance(mixed), luminance([R, G, B])].sort((x, y) => y - x) as [number, number];
  return (hi + 0.05) / (lo + 0.05);
}

/** `color` composited over `under`, as an opaque `#rrggbb`. */
function flatten(color: string, under: string): string {
  if (color.length === 7) return color;
  const alpha = Number.parseInt(color.slice(7, 9), 16) / 255;
  const mix = [1, 3, 5].map((at) => {
    const top = Number.parseInt(color.slice(at, at + 2), 16);
    const bottom = Number.parseInt(under.slice(at, at + 2), 16);
    return Math.round(top * alpha + bottom * (1 - alpha))
      .toString(16)
      .padStart(2, "0");
  });
  return `#${mix.join("")}`;
}

type Entry = Record<string, unknown> & { id: string };
const UI_FIELDS = ["viewBg", "windowBg", "popoverBg", "accent", "accentText", "edgeLit"] as const;
type UiEntry = Entry & Record<(typeof UI_FIELDS)[number] | keyof typeof floors, string>;
type TerminalEntry = Entry & { bg: string; fg: string; ansi: string[] };

// Text tokens need 4.5:1, the rest 3:1, on the view, the window and popovers.
const floors = {
  lead: 4.5,
  dim: 4.5,
  bad: 4.5,
  warn: 4.5,
  faint: 3,
  accent: 3,
  global: 3,
  stateWorking: 3,
  stateIdle: 3,
  stateDown: 3,
};
const uiEntries = (builtins as Entry[]).filter((entry) => "accent" in entry) as UiEntry[];
const terminalEntries = (builtins as Entry[]).filter((entry) => "ansi" in entry) as TerminalEntry[];

describe("built-in palettes", () => {
  // libadwaita's own white on #3584e4; kept as upstream draws its buttons.
  const accentTextExempt = new Set(["adwaita-dark", "adwaita-light"]);

  it.each(uiEntries.map((entry) => [entry.id, entry] as const))("%s reads on every surface", (_id, entry) => {
    const view = entry.viewBg;
    const surfaces = [view, flatten(entry.windowBg, view), flatten(entry.popoverBg, view)];
    const misses: string[] = [];
    for (const [token, floor] of Object.entries(floors) as [keyof typeof floors, number][]) {
      for (const surface of surfaces) {
        const ratio = contrast(entry[token], surface);
        if (ratio < floor) misses.push(`${token} on ${surface}: ${ratio.toFixed(2)}`);
      }
    }
    for (const surface of surfaces.slice(0, 2)) {
      const ratio = contrast(entry.edgeLit, surface);
      if (ratio < 3) misses.push(`edgeLit on ${surface}: ${ratio.toFixed(2)}`);
    }
    if (!accentTextExempt.has(entry.id) && contrast(entry.accentText, entry.accent) < 4.5) {
      misses.push(`accentText on accent: ${contrast(entry.accentText, entry.accent).toFixed(2)}`);
    }
    // Working and idle must differ in lightness, not only in hue.
    if (contrast(entry.stateWorking, entry.stateIdle) < 1.4) misses.push("working and idle too close");
    expect(misses).toEqual([]);
  });

  it.each(terminalEntries.map((entry) => [entry.id, entry] as const))("%s keeps its text legible", (_id, entry) => {
    expect(contrast(entry.fg, entry.bg)).toBeGreaterThanOrEqual(4.5);
    // Ported palettes keep their upstream ANSI colours; SlopWorld's own meet the floors.
    if (!entry.id.startsWith("slopworld-")) return;
    const colors = [1, 2, 3, 4, 5, 6, 9, 10, 11, 12, 13, 14];
    expect(colors.filter((i) => contrast(entry.ansi[i]!, entry.bg) < 4.5)).toEqual([]);
    expect(contrast(entry.ansi[8]!, entry.bg)).toBeGreaterThanOrEqual(4);
  });

  it("tags every UI palette dark or light, defaults included", () => {
    for (const entry of uiEntries) expect(["dark", "light"]).toContain(entry.appearance);
    for (const slot of ["dark", "light"] as const) {
      expect(palettes({}, "ui").find(({ id }) => id === DEFAULT_THEMES[slot])?.appearance).toBe(slot);
    }
  });

  it("carries only the fields the loader reads", () => {
    for (const entry of builtins as Entry[]) expect(entry).not.toHaveProperty("link");
  });

  it("paints the terminal in the default dark theme before preferences load", () => {
    const basalt = palettes({}, "terminal").find(({ id }) => id === DEFAULT_THEMES.dark);
    expect(defaultTheme).toEqual(basalt?.terminal);
  });
});
