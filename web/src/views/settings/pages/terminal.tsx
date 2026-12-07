//! Appearance › Terminal: terminal scheme, font and cursor.

import { For } from "solid-js";
import { useApp } from "../../../app/context";
import { terminalFontPreference, terminalFontSpec } from "../../../platform/fonts";
import { css } from "../../../terminal/theme";
import { useValue } from "../../../ui/reactive";
import { appearance, MATCH_UI, palettes, terminalPalette } from "../../../ui/themes/themes";
import { FontPicker, Preview, ThemeImport } from "../AppearanceControls";
import { controls, Group, options } from "../controls";

export function Terminal() {
  const c = controls();
  const layers = useValue(useApp().services.preferences.layers);
  const font = useValue(terminalFontPreference);
  // Tracked: under "system" the OS scheme flips the preview without a preference change.
  const slot = useValue(appearance);
  const theme = () => terminalPalette(layers().shared, slot()).theme;
  const cursor = () => c.read("shared", "terminalCursor");
  return (
    <>
      <Group title="Palette and cursor" scope="shared">
        {c.select(
          "shared",
          "terminalTheme",
          "Terminal theme",
          () => [
            { value: MATCH_UI, label: "Match UI" },
            ...palettes(layers().shared, "terminal").map(({ id, label }) => ({ value: id, label })),
          ],
          MATCH_UI,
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
