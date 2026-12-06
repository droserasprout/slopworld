//! Appearance › Terminal: terminal scheme, font and cursor.

import { For } from "solid-js";
import { useApp } from "../../../app/context";
import { terminalFontPreference, terminalFontSpec } from "../../../platform/fonts";
import { css } from "../../../terminal/theme";
import { useValue } from "../../../ui/reactive";
import { DEFAULT_THEME, lightMode, palettes, systemPrefersLight, terminalPalette } from "../../../ui/themes/themes";
import { FontPicker, Preview, ThemeImport } from "../AppearanceControls";
import { controls, Group, options } from "../controls";

export function Terminal() {
  const c = controls();
  const layers = useValue(useApp().services.preferences.layers);
  const font = useValue(terminalFontPreference);
  // The page's light or dark mode as `applyAppearance` decides it, tracked: the
  // OS scheme flips the preview under "system" without a preference change.
  const systemLight = useValue(systemPrefersLight());
  const theme = () => terminalPalette(layers().shared, lightMode(layers().shared, systemLight())).theme;
  const cursor = () => c.read("shared", "terminalCursor");
  return (
    <>
      <Group title="Palette and cursor" scope="shared">
        {c.select(
          "shared",
          "terminalTheme",
          "Terminal theme",
          () => [
            { value: "match-ui", label: "Match UI" },
            { value: "default", label: "SlopWorld" },
            ...palettes(layers().shared, "terminal").map(({ id, label }) => ({ value: id, label })),
          ],
          DEFAULT_THEME,
        )}
        {c.select(
          "shared",
          "terminalCursor",
          "Cursor shape",
          options(
            ["application", "Follow application"],
            ["block", "Block"],
            ["beam", "Beam"],
            ["underline", "Underline"],
          ),
          "application",
        )}
        {c.text("shared", "terminalCursorColor", "Cursor color", "Use a hex color, or leave blank to use the theme.")}
        <ThemeImport kind="terminal" />
      </Group>
      <FontPicker kind="terminal" />
      <Preview>
        <pre
          style={{
            background: css(theme().bg),
            color: css(theme().fg),
            "font-family": terminalFontSpec(font()).family,
            "font-size": `${font().size}px`,
          }}
        >
          <span style={{ color: css(theme().ansi[10]!) }}>~/slopworld</span> $ git status{"\n"}
          <span>On branch main</span>
          {"\n"}
          <For each={theme().ansi}>{(color) => <span style={{ color: css(color) }}>█</span>}</For>
          {"\n"}${" "}
          <span style={{ color: css(theme().cursor) }}>
            {cursor() === "beam" ? "▏" : cursor() === "underline" ? "▁" : "█"}
          </span>
        </pre>
      </Preview>
    </>
  );
}
