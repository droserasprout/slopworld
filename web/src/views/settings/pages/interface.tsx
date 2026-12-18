//! Appearance › Interface: color scheme, font, scale and live preview.

import { useApp } from "../../../app/context";
import { Button, Status } from "../../../ui/kit/Fields";
import { useValue } from "../../../ui/reactive";
import { DEFAULT_COLOR_MODE, DEFAULT_THEMES, slotKey, slotPalettes } from "../../../ui/themes/themes";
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
          "colorMode",
          "Color mode",
          options(["dark", "Dark"], ["light", "Light"], ["system", "System"]),
          DEFAULT_COLOR_MODE,
          () => "Uses the dark or the light theme below. System follows the device.",
        )}
        {(["dark", "light"] as const).map((slot) =>
          c.select(
            "shared",
            slotKey(slot),
            slot === "dark" ? "Dark theme" : "Light theme",
            () => slotPalettes(layers().shared, slot).map(({ id, label }) => ({ value: id, label })),
            DEFAULT_THEMES[slot],
          ),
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
