import { describe, expect, it } from "vitest";
import { defaultTheme } from "../src/terminal/theme";
import {
  activeSlot,
  bounded,
  DEFAULT_THEMES,
  palettes,
  parseTheme,
  sidebarWidth,
  slotKey,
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
