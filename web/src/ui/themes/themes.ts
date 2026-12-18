//! Load the version-one palette format and adapt it to shell and canvas colors.

import { object, type PreferenceLayer, type PreferencesService } from "../../app/services/preferences";
import { Value } from "../../hub/value";
import { fontChoice, liveFontSources, resolveFont } from "../../platform/fontSources";
import { defaultTheme, type Rgb, type Theme } from "../../terminal/theme";
import builtins from "./builtins.json";

const tokens: Readonly<Record<string, string>> = {
  viewBg: "--bg",
  windowBg: "--surface-1",
  panel: "--surface-2",
  popoverBg: "--surface-3",
  edge: "--line",
  lead: "--fg",
  dim: "--fg-muted",
  faint: "--fg-faint",
  accent: "--accent",
  accentText: "--accent-fg",
  global: "--accent-2",
  edgeLit: "--focus-ring",
  rowOn: "--selection",
  stateWorking: "--working",
  stateIdle: "--idle",
  stateDown: "--down",
  bad: "--danger",
  warn: "--warning",
};
const isColor = (value: unknown): value is string =>
  typeof value === "string" && /^#(?:[\da-f]{6}|[\da-f]{8})$/i.test(value);

export interface Palette {
  readonly id: string;
  readonly label: string;
  /** Which slot a UI theme is drawn for; untagged themes suit both. */
  readonly appearance?: Appearance;
  readonly ui?: Readonly<Record<string, string>>;
  readonly terminal?: Theme;
  readonly selection?: string;
}

function rgb(color: string): Rgb {
  const packed = Number.parseInt(color.slice(1, 7), 16);
  return [(packed >> 16) & 255, (packed >> 8) & 255, packed & 255];
}

function palette(value: PreferenceLayer): Palette {
  const { version, id, label, fg, bg, cursor, cursorText, selection, ansi } = value;
  if (
    version !== 1 ||
    typeof id !== "string" ||
    !/^[a-z0-9][a-z0-9_-]{0,63}$/.test(id) ||
    id === "default" ||
    id === "match-ui" ||
    typeof label !== "string" ||
    !label.trim() ||
    label.length > 100
  ) {
    throw new Error("The theme needs a version of 1, a stable ID, and a label.");
  }
  const tag = value.appearance;
  if (tag !== undefined && tag !== "dark" && tag !== "light") {
    throw new Error("The theme's appearance is dark or light.");
  }
  if (typeof value.accent !== "undefined") {
    if (!isColor(value.accent) || !isColor(value.viewBg) || !isColor(value.lead)) {
      throw new Error("The UI theme needs accent, viewBg, and lead colors.");
    }
    const ui: Record<string, string> = {};
    for (const [field, token] of Object.entries(tokens)) {
      const color = value[field];
      if (color === undefined) continue;
      if (!isColor(color)) throw new Error(`Invalid color for ${field}.`);
      ui[token] = color;
    }
    return tag ? { id, label, appearance: tag, ui } : { id, label, ui };
  }
  if (
    !isColor(fg) ||
    !isColor(bg) ||
    !isColor(cursor) ||
    !isColor(cursorText) ||
    !Array.isArray(ansi) ||
    ansi.length !== 16 ||
    !ansi.every(isColor)
  ) {
    throw new Error("The terminal theme needs foreground, background, cursor, cursor text, and 16 ANSI colors.");
  }
  return {
    id,
    label,
    terminal: { fg: rgb(fg), bg: rgb(bg), cursor: rgb(cursor), cursorText: rgb(cursorText), ansi: ansi.map(rgb) },
    selection: isColor(selection) ? selection : undefined,
  };
}

/** Theme catalogs use a flat TOML record with string values and an ANSI array. */
export function parseTheme(text: string): Palette {
  const entries: Record<string, unknown> = Object.create(null);
  let pending = "";
  for (const raw of text.split(/\r?\n/)) {
    // Preserve '#' within either TOML string delimiter.
    const line = raw.match(/^(?:"(?:[^"\\]|\\.)*"|'[^']*'|[^"'#])*/)?.[0]?.trim() ?? "";
    if (!line) continue;
    pending += line;
    if (/^ansi\s*=\s*\[/.test(pending) && !pending.endsWith("]")) continue;
    const match = /^(\w+)\s*=\s*(.+)$/.exec(pending);
    if (!match) throw new Error("Invalid theme definition.");
    const [, name = "", rawValue = ""] = match;
    if (Object.hasOwn(entries, name)) throw new Error(`Duplicate theme field ${name}.`);
    entries[name] =
      rawValue.startsWith("'") && rawValue.endsWith("'")
        ? rawValue.slice(1, -1)
        : JSON.parse(rawValue.replace(/,\s*\]$/, "]"));
    pending = "";
  }
  if (pending) throw new Error("Incomplete theme definition.");
  return palette(entries);
}

const bundled = builtins.map(palette);

/**
 * The last catalog per kind and the imported texts it was built from. Every preference
 * write republishes the layers, so the same texts come back on each; reusing the list
 * keeps each palette (and its terminal theme) the same object.
 */
const catalogs = new Map<"ui" | "terminal", { texts: readonly unknown[]; entries: readonly Palette[] }>();

export function palettes(shared: PreferenceLayer, kind: "ui" | "terminal"): readonly Palette[] {
  const texts = Object.values(object(shared[kind === "ui" ? "uiThemes" : "terminalThemes"]));
  const cached = catalogs.get(kind);
  if (cached && cached.texts.length === texts.length && cached.texts.every((text, i) => text === texts[i])) {
    return cached.entries;
  }
  const values = new Map(bundled.filter((entry) => entry[kind]).map((entry) => [entry.id, entry]));
  for (const text of texts) {
    if (typeof text !== "string") continue;
    try {
      const entry = parseTheme(text);
      if (entry[kind]) values.set(entry.id, entry);
    } catch {
      // Invalid manually edited palettes fall back to the built-in catalog.
    }
  }
  // SlopWorld's own schemes lead the list.
  const pinned = (entry: Palette) => (entry.id.startsWith("slopworld-") ? 0 : 1);
  const entries = [...values.values()].sort((a, b) => pinned(a) - pinned(b) || a.label.localeCompare(b.label));
  catalogs.set(kind, { texts, entries });
  return entries;
}

/** Each slot's theme until someone picks one. */
export const DEFAULT_THEMES = { dark: "slopworld-moss", light: "adwaita-light" } as const;
export type Appearance = keyof typeof DEFAULT_THEMES;
/** The terminal follows the UI theme of the active slot unless it names its own. */
export const MATCH_UI = "match-ui";

const SLOT_KEYS = { dark: "uiThemeDark", light: "uiThemeLight" } as const;

/** The preference holding the theme of a slot. */
export function slotKey(slot: Appearance): string {
  return SLOT_KEYS[slot];
}

function uiThemeId(shared: PreferenceLayer, slot: Appearance): unknown {
  return shared[SLOT_KEYS[slot]] ?? DEFAULT_THEMES[slot];
}

function choose(entries: readonly Palette[], id: unknown): Palette | undefined {
  return entries.find((entry) => entry.id === id);
}

/** The UI themes a slot offers: its own and untagged ones, and its current choice whatever it is. */
export function slotPalettes(shared: PreferenceLayer, slot: Appearance): readonly Palette[] {
  const chosen = uiThemeId(shared, slot);
  return palettes(shared, "ui").filter(
    (entry) => !entry.appearance || entry.appearance === slot || entry.id === chosen,
  );
}

/** The UI palette of a slot: its chosen theme, else the slot's default. */
export function uiPalette(shared: PreferenceLayer, slot: Appearance): Palette | undefined {
  const entries = palettes(shared, "ui");
  return choose(entries, uiThemeId(shared, slot)) ?? choose(entries, DEFAULT_THEMES[slot]);
}

/** The terminal palette in effect: its own choice, else the active UI theme's terminal colors. */
export function terminalPalette(shared: PreferenceLayer, slot: Appearance): { theme: Theme; selection?: string } {
  const entries = palettes(shared, "terminal");
  const own = shared.terminalTheme ?? MATCH_UI;
  const entry =
    (own === MATCH_UI ? undefined : choose(entries, own)) ??
    choose(entries, uiThemeId(shared, slot)) ??
    choose(entries, DEFAULT_THEMES[slot]);
  const cursor = shared.terminalCursorColor;
  const theme = entry?.terminal ?? defaultTheme;
  return { theme: isColor(cursor) ? withCursor(theme, cursor) : theme, selection: entry?.selection };
}

let cursorTheme: { base: Theme; color: string; theme: Theme } | undefined;

/** `base` with a custom cursor colour; the same object while neither changes. */
function withCursor(base: Theme, color: string): Theme {
  if (cursorTheme?.base !== base || cursorTheme.color !== color) {
    cursorTheme = { base, color, theme: { ...base, cursor: rgb(color) } };
  }
  return cursorTheme.theme;
}

let systemScheme: Value<boolean> | undefined;

function systemPrefersLight(): Value<boolean> {
  if (!systemScheme) {
    const query = matchMedia("(prefers-color-scheme: light)");
    const value = new Value(query.matches);
    query.addEventListener("change", () => value.set(query.matches));
    systemScheme = value;
  }
  return systemScheme;
}

/** The color mode until someone picks one: follow the OS. */
export const DEFAULT_COLOR_MODE = "system";

/** The slot the color mode selects: always dark or light, or the OS preference for "system". */
export function activeSlot(shared: PreferenceLayer, systemLight: boolean): Appearance {
  const mode = shared.colorMode ?? DEFAULT_COLOR_MODE;
  return mode === "light" || (mode === "system" && systemLight) ? "light" : "dark";
}

/** The active slot, for views that draw outside CSS (terminal canvas, CodeMirror). */
export const appearance = new Value<Appearance>("dark");

/** The UI font size until someone sets one; the type scale is drawn for 14. */
export const DEFAULT_UI_FONT_SIZE = 13;

export function applyAppearance(preferences: PreferencesService): void {
  const system = systemPrefersLight();
  const root = document.documentElement;
  let fontRevision = 0;
  let fontIdentity = "";
  const update = () => {
    const { shared, device } = preferences.layers.get();
    const slot = activeSlot(shared, system.get());
    const selected = uiPalette(shared, slot);
    root.dataset.theme = slot;
    root.dataset.sidebarSide = device.sidebarSide === "right" ? "right" : "left";
    root.dataset.density = device.uiDensity === "compact" ? "compact" : "default";
    for (const token of Object.values(tokens)) {
      const color = selected?.ui?.[token];
      if (color) root.style.setProperty(token, color);
      else root.style.removeProperty(token);
    }
    appearance.set(slot);
    const uiSize = bounded(device.uiFontSize, 0, 24, DEFAULT_UI_FONT_SIZE) || DEFAULT_UI_FONT_SIZE;
    root.style.setProperty("--ui-font-scale", String(uiSize / 14));
    root.style.setProperty("--ui-scale", String(bounded(device.uiScale, 0.75, 1.75, 1)));
    root.style.setProperty("--sidebar-w", `${sidebarWidth(device.sidebarWidth)}px`);
    const font = typeof device.uiFont === "string" ? device.uiFont.trim() : "";
    const generation = preferences.hub.generation;
    const identity = JSON.stringify([font, generation, preferences.hub.connected]);
    if (identity === fontIdentity) return;
    fontIdentity = identity;
    const request = ++fontRevision;
    const apply = (names: readonly string[]) => {
      if (names.length)
        root.style.setProperty(
          "--font-ui",
          `${names.map((name) => JSON.stringify(name)).join(", ")}, system-ui, sans-serif`,
        );
      else root.style.removeProperty("--font-ui");
    };
    const choice = fontChoice(font, preferences.hub.transport.kind);
    apply(choice.family ? [choice.family] : []);
    void resolveFont("ui", choice, liveFontSources(preferences.hub)).then((families) => {
      if (request === fontRevision && generation === preferences.hub.generation) apply(families);
    });
  };
  system.subscribe(update);
  preferences.layers.subscribe(update);
  preferences.hub.status.subscribe(update);
  update();
}

export function bounded(value: unknown, minimum: number, maximum: number, fallback: number): number {
  return typeof value === "number" && Number.isFinite(value) ? Math.max(minimum, Math.min(maximum, value)) : fallback;
}

export const SIDEBAR_MIN_WIDTH = 150;
export const SIDEBAR_MAX_WIDTH = 460;

export function sidebarWidth(value: unknown): number {
  return Math.round(bounded(value, SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH, 270));
}
