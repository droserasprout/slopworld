//! Appearance › Interface: color scheme, font, scale and live preview.

import { useApp } from "../../../app/context";
import { Button, Status } from "../../../ui/kit/Fields";
import { useValue } from "../../../ui/reactive";
import { DEFAULT_THEME, palettes, uiPalette } from "../../../ui/themes/themes";
import { FontPicker, Preview, ThemeImport } from "../AppearanceControls";
import { controls, Group, options } from "../controls";

export function Appearance() {
  const c = controls();
  const layers = useValue(useApp().services.preferences.layers);
  return (
    <>
      <Group title="Color" scope="shared">
        {c.select(
          "shared",
          "uiTheme",
          "UI theme",
          () => [
            { value: "default", label: "SlopWorld" },
            ...palettes(layers().shared, "ui").map(({ id, label }) => ({ value: id, label })),
          ],
          DEFAULT_THEME,
        )}
        {c.select(
          "shared",
          "colorMode",
          "Color mode",
          options(["dark", "Dark"], ["light", "Light"], ["system", "System"]),
          "dark",
          () => {
            // A palette such as the default SlopWorld Calm fixes the UI's look.
            const fixed = uiPalette(layers().shared);
            return fixed
              ? `${fixed.label} is always ${fixed.light ? "light" : "dark"}. Color mode changes the SlopWorld theme and the plain terminal colors.`
              : undefined;
          },
        )}
        <ThemeImport kind="ui" />
      </Group>
      <FontPicker kind="ui" />
      <Group title="Display" scope="device">
        {c.number("device", "uiScale", "UI scale", 1, 0.75, 1.75, 0.05)}
      </Group>
      <Preview>
        <div class="settings-actions">
          <Button kind="primary">Primary</Button>
          <Button>Secondary</Button>
        </div>
        <Status>Agent connected</Status>
        <span class="muted">The quick brown fox jumps over the lazy dog.</span>
      </Preview>
    </>
  );
}
