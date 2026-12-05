//! Display: desktop fullscreen and idle inhibition.

import { useApp } from "../../../app/context";
import { windowError } from "../../../platform/window";
import { Status } from "../../../ui/kit/Fields";
import { useValue } from "../../../ui/reactive";
import { controls, Group } from "../controls";

export function DisplaySettings() {
  const { hub } = useApp();
  const c = controls();
  const error = useValue(windowError);
  // A browser shows the controls greyed out rather than an empty page.
  const browser = hub.transport.kind === "browser";
  const hint = browser ? "Available in the desktop app." : undefined;
  return <Group title="Window" scope="device">
    {c.check("device", "fullscreen", "Fullscreen", true, hint, browser)}
    {c.check("device", "inhibitScreensaver", "Inhibit screensaver", true, hint, browser)}
    <Status error={error()} />
  </Group>;
}
