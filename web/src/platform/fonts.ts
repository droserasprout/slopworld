//! Terminal font preferences and platform fallback chains. Settings may read or
//! update preferences independently of pane lifetime.

import { invoke } from "@tauri-apps/api/core";
import { Value } from "../hub/value";
import { media } from "../protocol/gen/routes";
import type { FontSpec } from "../terminal/renderer";
import { clientHeaders } from "../transport/browserProof";
import { daemonPath } from "../transport/daemonPath";
import type { ClipboardHost } from "./clipboard";

export interface TerminalFontPreference {
  readonly family: string;
  readonly size: number;
}

/**
 * Three quarters of the browser's default text size: 12 px at the usual 16 px, larger
 * where the user raised it. 12 when there is no document to ask.
 */
export function defaultTerminalSize(medium = browserMediumSize()): number {
  return medium > 0 ? Math.min(40, Math.max(8, Math.round(medium * 0.75))) : 12;
}

/** The user's default font size: `medium` ignores any size the page sets on the root. */
function browserMediumSize(): number {
  if (typeof document === "undefined" || !document.body) return 0;
  const probe = document.createElement("span");
  probe.style.cssText = "position:absolute;visibility:hidden;font-size:medium";
  document.body.append(probe);
  const size = Number.parseFloat(getComputedStyle(probe).fontSize);
  probe.remove();
  return Number.isFinite(size) ? size : 0;
}

export const DEFAULT_TERMINAL_FONT: TerminalFontPreference = { family: "", size: defaultTerminalSize() };

function normalize(value: Partial<TerminalFontPreference>): TerminalFontPreference {
  return {
    family: typeof value.family === "string" ? value.family.trim() : "",
    size: Number.isFinite(value.size) ? Math.min(40, Math.max(8, Math.round(value.size!))) : DEFAULT_TERMINAL_FONT.size,
  };
}

/** The live font. `bindPreferences` seeds it from the device layer and saves changes there. */
export const terminalFontPreference = new Value<TerminalFontPreference>(DEFAULT_TERMINAL_FONT);

export function setTerminalFont(preference: Partial<TerminalFontPreference>): void {
  terminalFontPreference.set(normalize({ ...terminalFontPreference.get(), ...preference }));
}

/** Auto's order of preference; `theme.css` names the same families for first paint. */
export const PREFERRED_FONTS: Readonly<Record<"ui" | "terminal", readonly string[]>> = {
  ui: ["Inter", "Noto Sans", "DejaVu Sans"],
  terminal: ["JetBrainsMono Nerd Font Mono", "JetBrains Mono", "DejaVu Sans Mono", "Noto Sans Mono"],
};
const fallback = [...PREFERRED_FONTS.terminal, "Noto Color Emoji"];
/** Color emoji families, by name; daemon faces carry `emoji` in their alias. */
const isEmojiFamily = (name: string) => /emoji/i.test(name);
const nativeFallbacks = new Map<string, Promise<readonly string[]>>();

// Quote font names and escape CSS string delimiters.
const quoted = (names: readonly string[]) =>
  names.map((name) => `"${name.replace(/["\\\r\n\f]/g, (char) => `\\${char.charCodeAt(0).toString(16)} `)}"`);

/**
 * A CSS font stack ending in `generic`, then the emoji families. Emoji fonts carry the
 * ASCII digits, so before the generic one they would draw digits while a text face loads.
 */
export function fontStack(names: readonly string[], ...generic: readonly string[]): string {
  const text = names.filter((name) => !isEmojiFamily(name));
  return [...quoted(text), ...generic, ...quoted(names.filter(isEmojiFamily))].join(", ");
}

/** The terminal's font at `size`: the resolved families (`resolveFont`), then the defaults. */
export function terminalFontSpec(size: number, resolved: readonly string[] = []): FontSpec {
  const names = [...new Set([...resolved, ...fallback].filter(Boolean))];
  const family = fontStack(names, "monospace");
  return { size, family, emoji: `${quoted(names.filter(isEmojiFamily)).join(", ")}, ${family}` };
}

export function systemFontFallbacks(host: ClipboardHost, family: string): Promise<readonly string[]> {
  if (host === "browser") return Promise.resolve([]);
  let found = nativeFallbacks.get(family);
  if (!found) {
    found = invoke<string[]>("terminal_font_fallbacks", { family }).catch(() => {
      nativeFallbacks.delete(family);
      return [];
    });
    nativeFallbacks.set(family, found);
  }
  return found;
}

export function watchPixelRatio(changed: () => void): () => void {
  let query = matchMedia(`(resolution: ${devicePixelRatio}dppx)`);
  function update() {
    query.removeEventListener("change", update);
    query = matchMedia(`(resolution: ${devicePixelRatio}dppx)`);
    query.addEventListener("change", update);
    changed();
  }
  query.addEventListener("change", update);
  return () => query.removeEventListener("change", update);
}

interface BrowserFont {
  readonly family?: string;
  readonly hash: string;
  readonly coverage: readonly (readonly [number, number])[];
}

const browserFaces = new Map<string, FontFace>();
const browserCatalogs = new Map<string, Promise<readonly string[]>>();
let browserGeneration = -1;

function registerFace(font: BrowserFont): FontFace {
  const cached = browserFaces.get(font.hash);
  if (cached) return cached;
  const range = font.coverage
    .map(([first, last]) => {
      const start = first.toString(16);
      return first === last ? `U+${start}` : `U+${start}-${last.toString(16)}`;
    })
    .join(", ");
  // Page-relative: under a proxy sub-path the session cookie is limited to that path.
  const url = daemonPath(media.fontObject.replace(":hash", font.hash));
  // The alias keeps the emoji role visible to `terminalFontSpec`.
  const alias = isEmojiFamily(font.family ?? "") ? `slop-emoji-${font.hash}` : `slop-${font.hash}`;
  const face = new FontFace(alias, `url("${url}")`, { unicodeRange: range });
  document.fonts.add(face);
  browserFaces.set(font.hash, face);
  return face;
}

/** Register the ordered daemon faces. The browser loads fallback coverage on use. */
export function browserFontFallbacks(family: string, generation: number): Promise<readonly string[]> {
  if (browserGeneration !== generation) {
    browserGeneration = generation;
    browserCatalogs.clear();
    // Keep loaded immutable faces through reconnect. Retry faces whose download failed.
    for (const [hash, face] of browserFaces) {
      if (face.status !== "error") continue;
      document.fonts.delete(face);
      browserFaces.delete(hash);
    }
  }
  const cached = browserCatalogs.get(family);
  if (cached) return cached;
  const query = new URLSearchParams({ family });
  const loading = fetch(`${daemonPath(media.fontCatalog)}?${query}`, {
    headers: clientHeaders(),
    credentials: "same-origin",
    redirect: "error",
  })
    .then(async (response) => {
      if (!response.ok) throw new Error(`Font catalog HTTP ${response.status}`);
      const { faces } = (await response.json()) as { faces: BrowserFont[] };
      if (browserGeneration !== generation) return [];
      const registered = faces
        .filter((font) => /^[0-9a-f]{64}$/.test(font.hash) && font.coverage.length > 0)
        .map(registerFace);
      await registered[0]?.load().catch(() => undefined);
      if (browserGeneration !== generation) return [];
      return registered.filter((face) => face.status !== "error").map((face) => face.family);
    })
    .catch(() => {
      if (browserCatalogs.get(family) === loading) browserCatalogs.delete(family);
      return [];
    });
  browserCatalogs.set(family, loading);
  return loading;
}

export interface InstalledFont {
  readonly family: string;
  readonly monospace: boolean;
}
