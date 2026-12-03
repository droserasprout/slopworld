//! Workspace clock controlled by locale and placement preferences.

import { createSignal, onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import { useValue } from "../../ui/reactive";
import { formatLocal } from "../../platform/locale";

export function WorkspaceClock() {
  const layers = useValue(useApp().services.preferences.layers);
  const [now, setNow] = createSignal(new Date());
  onSettled(() => {
    const timer = setInterval(() => setNow(new Date()), 1000);
    return () => clearInterval(timer);
  });
  const position = () => layers().device.statusbarClockPosition ??
    (layers().device.statusbarClock === "off" ? "hidden" : "right");
  return <Show when={position() !== "hidden"}>
    <time class={["statusbar-clock", { centered: position() === "center" }]}
      title={formatLocal(now(), layers().device)}>
      {formatLocal(now(), {
        ...layers().device,
        timeFormat: layers().device.timeFormat ?? (layers().device.statusbarClock === "12h" ? "12-hour" : "24-hour"),
      }, "time")}
    </time>
  </Show>;
}
