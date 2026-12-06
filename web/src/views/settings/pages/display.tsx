//! Display: fullscreen (the window, or the browser page) and idle inhibition.

import { useApp } from "../../../app/context";
import { browserFullscreen, escapeCaptured, setBrowserFullscreen } from "../../../platform/fullscreen";
import { windowError } from "../../../platform/window";
import { Checkbox, Status } from "../../../ui/kit/Fields";
import { useValue } from "../../../ui/reactive";
import { controls, Group, SettingRow } from "../controls";

export function DisplaySettings() {
  const { hub } = useApp();
  const c = controls();
  const error = useValue(windowError);
  const browser = hub.transport.kind === "browser";
  const fullscreen = useValue(browserFullscreen);
  // A browser's fullscreen is the page's own state, not a saved preference;
  // what it cannot do is greyed out rather than hidden.
  return (
    <Group title="Window" scope="device">
      {browser ? (
        <SettingRow
          label="Fullscreen"
          hint={
            escapeCaptured()
              ? "Use browser fullscreen. Escape stays with SlopWorld; hold Escape to leave fullscreen."
              : "Use browser fullscreen. Escape leaves fullscreen."
          }
        >
          <Checkbox bare label="Fullscreen" checked={fullscreen} onChange={setBrowserFullscreen} />
        </SettingRow>
      ) : (
        c.check("device", "fullscreen", "Fullscreen", true)
      )}
      {c.check(
        "device",
        "inhibitScreensaver",
        "Inhibit screensaver",
        true,
        browser ? "Available in the desktop app." : undefined,
        browser,
      )}
      <Status error={error()} />
    </Group>
  );
}
