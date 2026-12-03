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
  if (hub.transport.kind === "browser") return <p>Window controls are available in the desktop app.</p>;
  return <Group title="Window" scope="device">
    {c.check("device", "fullscreen", "Fullscreen", true)}
    {c.check("device", "inhibitScreensaver", "Inhibit screensaver", true)}
    <Status error={error()} />
  </Group>;
}
