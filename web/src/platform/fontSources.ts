//! Where a UI or terminal font comes from, and the one Auto rule both follow.
//!
//! A font preference is "" (Auto), `device:Family` or `host:Family`. Auto takes the first
//! preferred family this device has, else the first the daemon host has (delivered by
//! the daemon), else the system default. A desktop app on the daemon's own machine has
//! one font list, so there the host is the device.

import { invoke } from "@tauri-apps/api/core";
import type { Hub } from "../hub/hub";
import { media } from "../protocol/gen/routes";
import { browserFontFallbacks, type InstalledFont, PREFERRED_FONTS, systemFontFallbacks } from "./fonts";

export type FontKind = "ui" | "terminal";
export type FontSource = "device" | "host";
export type FontPlatform = "browser" | "tauri";

export interface FontChoice {
  readonly source: FontSource | "auto";
  readonly family: string;
}

export const PREFERRED = PREFERRED_FONTS;

export const fontValue = (source: FontSource, family: string) => `${source}:${family}`;

export function fontChoice(value: unknown, platform: FontPlatform): FontChoice {
  const text = typeof value === "string" ? value.trim() : "";
  if (!text) return { source: "auto", family: "" };
  const tagged = /^(device|host):(.*)$/s.exec(text);
  const family = tagged?.[2]?.trim();
  if (tagged && family) return { source: tagged[1] as FontSource, family };
  // A bare name predates the two lists: the browser took it from the host, the desktop
  // app from its own machine.
  return { source: platform === "browser" ? "host" : "device", family: text };
}

/** What resolution needs to know about the two machines; tests stand in for it. */
export interface FontSources {
  readonly platform: FontPlatform;
  /** The desktop app runs on the daemon's machine, so the two font lists are one. */
  sameMachine(): Promise<boolean>;
  deviceHas(family: string, kind: FontKind): Promise<boolean>;
  hostFamilies(): Promise<readonly InstalledFont[]>;
  /** The host's faces for a family, registered here; their CSS names in order. */
  hostFaces(family: string): Promise<readonly string[]>;
  /** Device coverage behind a family ("" for the system default), where the platform knows it. */
  deviceFallbacks(family: string, kind: FontKind): Promise<readonly string[]>;
}

const same = (a: string, b: string) => a.localeCompare(b, undefined, { sensitivity: "accent" }) === 0;

/** What Auto settles on: a preferred family on this device or the host, else none. */
export async function autoFont(kind: FontKind, sources: FontSources): Promise<FontChoice> {
  for (const family of PREFERRED[kind]) if (await sources.deviceHas(family, kind)) return { source: "device", family };
  if (!(await sources.sameMachine())) {
    const offered = await sources.hostFamilies().catch(() => []);
    for (const family of PREFERRED[kind]) {
      if (offered.some((font) => same(font.family, family) && (kind === "ui" || font.monospace))) {
        return { source: "host", family };
      }
    }
  }
  return { source: "auto", family: "" };
}

/** The CSS family names, in order, for a preference; empty leaves the CSS defaults. */
export async function resolveFont(kind: FontKind, choice: FontChoice, sources: FontSources): Promise<string[]> {
  const local = await sources.sameMachine();
  const device = async (family: string) => [family, ...(await sources.deviceFallbacks(family, kind))];
  const host = async (family: string) => (local ? device(family) : [...(await sources.hostFaces(family)), family]);
  const settled = choice.source === "auto" ? await autoFont(kind, sources) : choice;
  if (settled.source === "device") return device(settled.family);
  if (settled.source === "host") return host(settled.family);
  return [...(await sources.deviceFallbacks("", kind))];
}

// --- The live sources ---

/** Whether `family` renders differently from each generic family: installed, by name. */
function probeLocalFont(family: string): boolean {
  if (typeof document === "undefined") return false;
  const context = document.createElement("canvas").getContext("2d");
  if (!context) return false;
  const sample = "mmmmmmmmmmlli1|WW@#ã";
  const quoted = `"${family.replace(/["\\]/g, "\\$&")}"`;
  return ["monospace", "serif", "sans-serif"].some((generic) => {
    context.font = `72px ${generic}`;
    const plain = context.measureText(sample).width;
    context.font = `72px ${quoted}, ${generic}`;
    return context.measureText(sample).width !== plain;
  });
}

/** Whether a family set by name has one advance for every glyph. */
function probeMonospace(family: string): boolean {
  if (typeof document === "undefined") return false;
  const context = document.createElement("canvas").getContext("2d");
  if (!context) return false;
  context.font = `72px "${family.replace(/["\\]/g, "\\$&")}", serif`;
  return context.measureText("iiiiiiiiii").width === context.measureText("MMMMMMMMMM").width;
}

let deviceCatalog: Promise<readonly InstalledFont[]> | undefined;

/** The desktop machine's fonts (fontconfig); a browser cannot list them without asking. */
export function desktopFonts(fresh = false): Promise<readonly InstalledFont[]> {
  if (fresh) deviceCatalog = undefined;
  deviceCatalog ??= invoke<InstalledFont[]>("window_installed_fonts").catch((error) => {
    deviceCatalog = undefined;
    throw error;
  });
  return deviceCatalog;
}

interface LocalFontData {
  readonly family: string;
}
type LocalFontQuery = () => Promise<readonly LocalFontData[]>;
const localFontQuery = () =>
  typeof window === "undefined" ? undefined : (window as { queryLocalFonts?: LocalFontQuery }).queryLocalFonts;

/** Chromium can list this device's fonts after a permission prompt. */
export const canListBrowserFonts = () => typeof localFontQuery() === "function";

/** Whether the browser already has permission, so listing asks nothing. */
export async function browserFontsGranted(): Promise<boolean> {
  if (!canListBrowserFonts()) return false;
  try {
    const status = await navigator.permissions.query({ name: "local-fonts" as PermissionName });
    return status.state === "granted";
  } catch {
    return false;
  }
}

/** This device's families through the Local Font Access API; asks for permission. */
export async function browserFonts(): Promise<readonly InstalledFont[]> {
  const query = localFontQuery();
  if (!query) return [];
  const families = [...new Set((await query.call(window)).map(({ family }) => family))].sort();
  return families.map((family) => ({ family, monospace: probeMonospace(family) }));
}

let localHostname: Promise<string> | undefined;

/** The daemon's fonts, for the Host list and Auto's second step. */
export async function hostFonts(hub: Hub): Promise<readonly InstalledFont[]> {
  const bytes = await hub.transport.http("GET", media.fontCatalog);
  return (JSON.parse(new TextDecoder().decode(bytes)) as { families: InstalledFont[] }).families;
}

interface HostFace {
  readonly family?: string;
  readonly hash: string;
  readonly coverage: readonly (readonly [number, number])[];
}

const desktopFaces = new Map<string, Promise<FontFace | undefined>>();

/**
 * The desktop webview cannot fetch daemon URLs, so a host font comes over IPC whole:
 * only the chosen family's own faces, with glyph fallback left to the device's fonts.
 */
async function desktopHostFaces(hub: Hub, family: string): Promise<readonly string[]> {
  const query = new URLSearchParams({ family });
  const bytes = await hub.transport.http("GET", `${media.fontCatalog}?${query}`);
  const { faces } = JSON.parse(new TextDecoder().decode(bytes)) as { faces: HostFace[] };
  const own = faces.filter((face) => face.family && same(face.family, family) && /^[0-9a-f]{64}$/.test(face.hash));
  const loaded = await Promise.all(
    own.map((face) => {
      let pending = desktopFaces.get(face.hash);
      if (!pending) {
        pending = hub.transport
          .http("GET", media.fontObject.replace(":hash", face.hash))
          .then(async (data) => {
            const loaded = await new FontFace(`slop-${face.hash}`, new Uint8Array(data)).load();
            document.fonts.add(loaded);
            return loaded;
          })
          .catch(() => {
            desktopFaces.delete(face.hash);
            return undefined;
          });
        desktopFaces.set(face.hash, pending);
      }
      return pending;
    }),
  );
  return [...new Set(loaded.flatMap((face) => (face ? [face.family] : [])))];
}

/** The sources for this window and its daemon connection. */
export function liveFontSources(hub: Hub): FontSources {
  const platform: FontPlatform = hub.transport.kind;
  return {
    platform,
    async sameMachine() {
      if (platform !== "tauri") return false;
      const daemon = hub.capabilities.get()?.hostname;
      if (!daemon) return false;
      localHostname ??= invoke<string>("window_hostname").catch(() => "");
      return (await localHostname) === daemon;
    },
    async deviceHas(family, kind) {
      if (platform === "browser") return probeLocalFont(family) && (kind === "ui" || probeMonospace(family));
      const fonts = await desktopFonts().catch(() => []);
      return fonts.some((font) => same(font.family, family) && (kind === "ui" || font.monospace));
    },
    hostFamilies: () => (hub.connected ? hostFonts(hub) : Promise.resolve([])),
    hostFaces(family) {
      if (!hub.connected) return Promise.resolve([]);
      return platform === "browser"
        ? browserFontFallbacks(family, hub.generation)
        : desktopHostFaces(hub, family).catch(() => []);
    },
    deviceFallbacks: (family, kind) =>
      platform === "tauri" && kind === "terminal" ? systemFontFallbacks(platform, family) : Promise.resolve([]),
  };
}
