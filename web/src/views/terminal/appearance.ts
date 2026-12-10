//! The terminal's font and colours: the font preference with its resolved fallbacks,
//! line height, ligatures and the pixel ratio; the palette of the theme in use.

import type { PreferencesService } from "../../app/services/preferences";
import type { Hub } from "../../hub/hub";
import type { ClipboardHost } from "../../platform/clipboard";
import {
  browserFontFallbacks,
  systemFontFallbacks,
  terminalFontPreference,
  terminalFontSpec,
  watchPixelRatio,
} from "../../platform/fonts";
import type { TerminalRenderer } from "../../terminal/renderer";
import { tint } from "../../terminal/theme";
import { appearance, bounded, terminalPalette } from "../../ui/themes/themes";

export interface AppearanceTarget {
  readonly hub: Hub;
  readonly preferences: PreferencesService;
  readonly platform: ClipboardHost;
  /** Null once the pane is gone. */
  renderer(): TerminalRenderer | null;
  canvas(): HTMLCanvasElement;
  host(): HTMLElement;
  /** The cell size changed: fit the grid again and repaint. */
  measured(): void;
  /** The colours changed: repaint. */
  repaint(): void;
}

export class TerminalAppearance {
  /** The selection tint the renderer paints with. */
  selectionColor = "";
  /** Bumped by every font change and by `start`'s stop; an older lookup never applies. */
  #fontRevision = 0;
  #families: readonly string[] = [];

  constructor(private readonly target: AppearanceTarget) {}

  /** Apply the font and the theme now and follow their sources; returns the stop function. */
  start(): () => void {
    const { hub, preferences, platform } = this.target;
    const measure = () => this.#measure();
    const resolve = () => this.#resolveFont();
    const theme = new MutationObserver(() => this.#applyTheme());
    theme.observe(document.documentElement, { attributes: true });
    let { terminalLineHeight: lineHeight, terminalLigatures: ligatures } = preferences.layers.get().device;
    const offPreferences = preferences.layers.subscribe(({ device }) => {
      if (lineHeight !== device.terminalLineHeight || ligatures !== device.terminalLigatures) {
        lineHeight = device.terminalLineHeight;
        ligatures = device.terminalLigatures;
        measure();
      }
      this.#applyTheme();
    });
    const offFont = terminalFontPreference.subscribe(resolve);
    const offReconnect = platform === "browser" ? hub.onConnected(resolve) : () => {};
    const offRatio = watchPixelRatio(measure);
    document.fonts.addEventListener("loadingdone", measure);
    this.#applyTheme();
    resolve();
    return () => {
      this.#fontRevision++;
      theme.disconnect();
      offPreferences();
      offFont();
      offReconnect();
      offRatio();
      document.fonts.removeEventListener("loadingdone", measure);
    };
  }

  #measure(): void {
    const renderer = this.target.renderer();
    if (!renderer) return;
    const font = terminalFontSpec(terminalFontPreference.get(), this.#families, this.target.platform);
    const { device } = this.target.preferences.layers.get();
    renderer.setFont({
      ...font,
      lineHeight: bounded(device.terminalLineHeight, 1, 2, 1.1),
      ligatures: device.terminalLigatures !== false,
    });
    this.target.measured();
  }

  /** Measure with the bare family at once, then again with its fallbacks once they are known. */
  #resolveFont(): void {
    const { hub, platform } = this.target;
    const revision = ++this.#fontRevision;
    const generation = hub.generation;
    const { family } = terminalFontPreference.get();
    this.#families = [];
    this.#measure();
    const loading =
      platform === "browser"
        ? hub.connected
          ? browserFontFallbacks(family, generation)
          : Promise.resolve([])
        : systemFontFallbacks(platform, family);
    void loading.then((resolved) => {
      if (revision !== this.#fontRevision || (platform === "browser" && generation !== hub.generation)) return;
      this.#families = resolved;
      this.#measure();
    });
  }

  #applyTheme(): void {
    const { canvas, host, renderer } = this.target;
    const palette = terminalPalette(this.target.preferences.layers.get().shared, appearance.get());
    // Theme selections are opaque colours meant as a tint.
    this.selectionColor = palette.selection
      ? tint(palette.selection, 0.35)
      : getComputedStyle(host()).getPropertyValue("--selection").trim();
    renderer()?.setTheme(palette.theme);
    renderer()?.invalidate();
    canvas().style.backgroundColor = `rgb(${palette.theme.bg.join(" ")})`;
    host().style.setProperty("--terminal-background", canvas().style.backgroundColor);
    this.target.repaint();
  }
}
